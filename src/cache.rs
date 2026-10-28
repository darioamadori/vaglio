//! What Bitbucket, GitHub and Jira answered, shared by every vaglio on the machine. herdr opens
//! one vaglio per tab, and each one asking for the same branches on its own got Bitbucket to
//! answer 429: now each answer is asked for by whichever vaglio first finds it stale, while the
//! others read it from disk.
//!
//! One JSON file per question in `$XDG_CACHE_HOME/vaglio` (default `~/.cache/vaglio`), and a
//! `.lock` file next to it while a vaglio is asking.

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// Longer than any question takes (curl gives up after 15 s, and Jira may chain three calls): a
/// lock this old was left by a vaglio that died while asking.
const LOCK_STALE: Duration = Duration::from_secs(60);

pub fn dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| crate::source::home().join(".cache"))
        .join("vaglio")
}

/// The answer to `key`: the stored one while `fresh` says it still holds, else `ask`'s, stored
/// for everyone. `ask` gets the stale answer and returns `None` to keep it. While another vaglio
/// is asking, the stale answer comes back, or `None` when there is none yet. `force` asks even
/// when the stored answer is fresh.
pub fn shared<T, F, A>(key: &str, force: bool, fresh: F, ask: A) -> Option<T>
where
    T: Serialize + DeserializeOwned,
    F: Fn(&T) -> Duration,
    A: FnOnce(Option<&T>) -> Option<T>,
{
    shared_in(&dir(), key, force, fresh, ask)
}

fn shared_in<T, F, A>(dir: &Path, key: &str, force: bool, fresh: F, ask: A) -> Option<T>
where
    T: Serialize + DeserializeOwned,
    F: Fn(&T) -> Duration,
    A: FnOnce(Option<&T>) -> Option<T>,
{
    let holds = |stored: &Option<(T, Duration)>| stored.as_ref().is_some_and(|(value, age)| *age < fresh(value));
    let stored = read::<T>(dir, key);
    if !force && holds(&stored) {
        return stored.map(|(value, _)| value);
    }
    let Some(_lock) = Lock::take(dir, key) else { return stored.map(|(value, _)| value) };
    // Another vaglio may have answered between the read and the lock.
    let stored = read::<T>(dir, key);
    if !force && holds(&stored) {
        return stored.map(|(value, _)| value);
    }
    let stale = stored.map(|(value, _)| value);
    match ask(stale.as_ref()) {
        Some(answer) => {
            write(dir, key, &answer);
            Some(answer)
        }
        None => stale,
    }
}

/// Drops the stored answer to `key`, so the next look asks again.
pub fn forget(key: &str) {
    let _ = fs::remove_file(path(&dir(), key, "json"));
}

/// Tells every vaglio to leave `service` alone for `wait`.
pub fn pause(service: &str, wait: Duration) {
    pause_in(&dir(), service, wait);
}

/// How long `service` is still paused for.
pub fn paused(service: &str) -> Option<Duration> {
    paused_in(&dir(), service)
}

fn pause_in(dir: &Path, service: &str, wait: Duration) {
    let until = SystemTime::now() + wait;
    write(dir, &format!("pause/{service}"), &until.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs());
}

fn paused_in(dir: &Path, service: &str) -> Option<Duration> {
    let (until, _) = read::<u64>(dir, &format!("pause/{service}"))?;
    (UNIX_EPOCH + Duration::from_secs(until)).duration_since(SystemTime::now()).ok().filter(|left| !left.is_zero())
}

/// `bitbucket/ws/repo/feature/x` → `bitbucket%2Fws%2Frepo%2Ffeature%2Fx.json`: one flat file.
fn path(dir: &Path, key: &str, ext: &str) -> PathBuf {
    dir.join(format!("{}.{ext}", crate::pr::percent_encode(key)))
}

/// The stored answer and its age.
fn read<T: DeserializeOwned>(dir: &Path, key: &str) -> Option<(T, Duration)> {
    let json: Value = serde_json::from_slice(&fs::read(path(dir, key, "json")).ok()?).ok()?;
    let at = UNIX_EPOCH + Duration::from_secs(json["at"].as_u64()?);
    let value = serde_json::from_value(json["value"].clone()).ok()?;
    // A clock set back makes the answer younger, never older.
    Some((value, SystemTime::now().duration_since(at).unwrap_or_default()))
}

/// Written aside and renamed into place, so a reader never sees half a file.
fn write<T: Serialize>(dir: &Path, key: &str, value: &T) {
    let at = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let Ok(body) = serde_json::to_vec(&json!({ "at": at, "value": value })) else { return };
    let _ = fs::create_dir_all(dir);
    let target = path(dir, key, "json");
    let aside = target.with_extension(format!("json.{}", std::process::id()));
    if fs::write(&aside, body).is_ok() && fs::rename(&aside, &target).is_err() {
        let _ = fs::remove_file(&aside);
    }
}

/// Held while this vaglio asks; the file goes when it drops.
struct Lock(PathBuf);

impl Lock {
    fn take(dir: &Path, key: &str) -> Option<Lock> {
        let _ = fs::create_dir_all(dir);
        let file = path(dir, key, "lock");
        let create = || OpenOptions::new().write(true).create_new(true).open(&file);
        if create().is_ok() {
            return Some(Lock(file));
        }
        let age = fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|age| age > LOCK_STALE) && fs::remove_file(&file).is_ok() && create().is_ok() {
            return Some(Lock(file));
        }
        None
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::fs::File;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vaglio-cache-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    const MINUTE: Duration = Duration::from_secs(60);

    #[test]
    fn a_fresh_answer_is_read_not_asked_for() {
        let dir = scratch("fresh");
        let asked = Cell::new(0);
        let ask = |_: Option<&String>| {
            asked.set(asked.get() + 1);
            Some(format!("answer {}", asked.get()))
        };
        assert_eq!(shared_in(&dir, "k", false, |_| MINUTE, ask).as_deref(), Some("answer 1"));
        assert_eq!(shared_in(&dir, "k", false, |_| MINUTE, ask).as_deref(), Some("answer 1"));
        assert_eq!(asked.get(), 1);
        // Stale for everyone: asked again, and the new answer is the stored one.
        assert_eq!(shared_in(&dir, "k", false, |_| Duration::ZERO, ask).as_deref(), Some("answer 2"));
        assert_eq!(shared_in(&dir, "k", false, |_| MINUTE, ask).as_deref(), Some("answer 2"));
        // `r` asks even when the answer is fresh.
        assert_eq!(shared_in(&dir, "k", true, |_| MINUTE, ask).as_deref(), Some("answer 3"));
        assert_eq!(asked.get(), 3);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ask_may_keep_the_stale_answer() {
        let dir = scratch("keep");
        shared_in(&dir, "k", false, |_| MINUTE, |_| Some(1u32));
        let kept = shared_in(&dir, "k", false, |_| Duration::ZERO, |stale: Option<&u32>| {
            assert_eq!(stale, Some(&1));
            None
        });
        assert_eq!(kept, Some(1));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn while_another_vaglio_asks_the_stale_answer_stands() {
        let dir = scratch("locked");
        let never = |_: Option<&u32>| -> Option<u32> { panic!("asked while another vaglio was asking") };
        let lock = Lock::take(&dir, "k").unwrap();
        assert_eq!(shared_in(&dir, "k", false, |_| MINUTE, never), None);
        drop(lock);
        shared_in(&dir, "k", false, |_| MINUTE, |_| Some(7u32));
        let _lock = Lock::take(&dir, "k").unwrap();
        assert_eq!(shared_in(&dir, "k", true, |_| MINUTE, never), Some(7));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lock_left_by_a_dead_vaglio_is_broken() {
        let dir = scratch("dead");
        let lock = Lock::take(&dir, "k").unwrap();
        assert!(Lock::take(&dir, "k").is_none());
        let old = SystemTime::now() - LOCK_STALE - MINUTE;
        File::options().write(true).open(&lock.0).unwrap().set_modified(old).unwrap();
        std::mem::forget(lock);
        assert!(Lock::take(&dir, "k").is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pause_runs_out() {
        let dir = scratch("pause");
        assert_eq!(paused_in(&dir, "bitbucket"), None);
        pause_in(&dir, "bitbucket", Duration::from_secs(600));
        assert!(paused_in(&dir, "bitbucket").is_some_and(|left| left > Duration::from_secs(590)));
        pause_in(&dir, "bitbucket", Duration::ZERO);
        assert_eq!(paused_in(&dir, "bitbucket"), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
