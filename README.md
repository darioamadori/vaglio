# vaglio

*Passare al vaglio*: to look something over, carefully, before it goes through.

`vaglio` is a small terminal pane that answers one question while an AI agent writes code for
you: **what has this task changed so far?** It lists every file each of your worktrees changed
against the branch it will merge into, grouped per worktree, and opens any of them in a
delta-style diff: line numbers on both sides, syntax colours, red and green lines, and the
exact words that changed.

```
 PROJ-42 checkout rework                                          6 file
─────────────────────────────────────────────────────────────────────────
 ● api                                                          +369 −31
   feature/PROJ-42-checkout-rework
   Draft   #128  PROJ-42: rework checkout discounts

   src/checkout
 ›     cart.py                                                   +48  −9
     A discounts.py                                             +120
       payment.py                                                +61 −22
   tests/checkout
     A test_discounts.py                                        +140

   web                                                            +44 −8
   feature/PROJ-42-checkout-ui
   Nessuna PR   p per crearla

   app/components
       CartSummary.tsx                                            +14 −2
   app/routes
       checkout.tsx                                               +30 −6

 ←   →     Design doc  2                                       PR → team
```

Press <kbd>Enter</kbd> and the list gives way to the diff, full pane:

```
 M src/checkout/cart.py                                            +48 −9   1/4
──────────────────────────────────────────────────────────────────────────
  3   3 │ import logging
  4     │ from datetime import datetime, timezone               ← red
      4 │ import random                                          ← green
      5 │ from datetime import datetime, timedelta, timezone    ← green, "timedelta," brighter
  5   6 │ from typing import Any
```

It is read-only on purpose. Commits, pushes and pull requests stay with whoever writes the code.

## What it compares

For each worktree, the working tree (commits, staged and unstaged changes, untracked files)
against its **merge base** with the integration branch: `origin/develop` when the repo has
one, `origin/main` otherwise. The list is therefore the pull request before it exists: the
same files, whichever chat or day produced them.

The list refreshes by itself. A file watcher re-reads a worktree the moment something in it
changes, and a three-second timer catches commits. An open diff redraws in place when the file
changes under it.

## Install

Needs a Rust toolchain (1.85+, edition 2024) and `git`.

```sh
git clone https://github.com/darioamadori/vaglio.git
cd vaglio
cargo install --path . --root ~/.local     # installs ~/.local/bin/vaglio
```

Any directory on your `PATH` works as the `--root`. After a `git pull`, run the same
`cargo install` again to update.

## Run

```sh
vaglio                         # the repo or worktree you are in (inside herdr or the
                               # Claude desktop app: the task's worktrees, see below)
vaglio ~/wt/a ~/wt/b           # these worktrees, one group each
```

Quit with <kbd>q</kbd>.

### Inside herdr

In a [herdr](https://herdr.dev) pane with no arguments, `vaglio` follows **the chat of its
tab**, the same way the file manager next to it does. It reads two state files, one absolute
path per line, and redraws whenever either changes:

```
<state>/tabs/<tab id>          # this chat's worktree
<state>/spaces/<workspace id>  # every chat's, in the workspace
```

The tab's worktree comes first, marked `●`, and is where the selection lands; when the chat
moves to another worktree, vaglio moves with it. The rest of the workspace follows, so a task
spread over several repos (say a backend and a frontend for one ticket) is one list, one group
per repo. Until a chat of the workspace works in a worktree, the list stays empty under the
workspace's name: a main checkout is not a task's work, so vaglio does not show one. Switching
branch inside a worktree needs nothing: the header follows within seconds.

Whatever writes those files decides what shows. In my setup it is a Claude Code hook that
moves the tab only at the edges of a turn: when the prompt names a branch or ticket, and at
`Stop`, to the last worktree the chat actually worked in (an edit, a git write, a `cd` there).
A chat that only peeks at another branch leaves the pane where it is. A worktree
that is removed simply drops out.

### In the Claude desktop app

In the Terminal panel beside a chat of the Claude desktop app, `vaglio` with no arguments
follows **that chat's sidebar Section**: every chat filed under one Section works on one task,
so the list is the worktrees of all of them, one group per worktree, each against the branch it
will merge into. The shell of that panel is started by the app, not by the chat, so nothing in
its environment names the chat: vaglio takes the chat that had the focus last (the app records
`lastFocusedAt` for each), which is the one on screen when you type `vaglio`, and stays with it.
The Section is read again every few seconds, so a chat filed or moved later takes its new
Section's worktrees. A chat started from another one sits nested under it in the sidebar, with no
Section of its own: it takes the Section of the chat it came from. `VAGLIO_CHAT=<chat id>` names
the chat instead.

What it reads sits under `<worktrees>/.workspaces/`, written by hooks of the chats:

```
<section id>.json     {"name", "worktrees": [{"path", ...}], "current"}   # every chat's worktrees
<section id>.docs     design documents, as below
<section id>.review   what /pr-review was last run with
```

`current`, the worktree a chat of the Section wrote in last, comes first with its green `●`. The
header shows the Section's name, and a ticket key in it works as in herdr.

### Config

The places vaglio looks are in `~/.config/vaglio/config.json` (or under `$XDG_CONFIG_HOME`).
Every key is optional, and the defaults are these:

```json
{
  "worktrees": "~/Developer/worktrees",
  "clones": "~/Developer",
  "state_dir": "~/.local/state/vaglio",
  "review_default": null,
  "slack": null
}
```

`worktrees` holds the task worktrees as `<repo>/<name>`: a pane opened on one of them follows it,
and each is named after its repo. `clones` holds the main checkouts, as `<repo>` or
`<category>/<repo>`, where a review looks for branches no worktree has (see below). `state_dir`
is `<state>`, the directory the hook writes; `VAGLIO_STATE_DIR` overrides it. `review_default`
is the clone a bare `/pr-review` reviews. `slack` is the channel the team hears about pull
requests in (see below).

## Pull requests

Under each worktree's header, vaglio shows the pull request of its branch (number, DRAFT /
OPEN / MERGED / DECLINED, title), or **nessuna PR** in red when the branch has none yet.
<kbd>p</kbd> opens it in the browser; when there is none, it pushes the branch and opens a draft
pull request into the integration branch, titled after the branch's first commit. Every vaglio
on the machine shares the answers (`~/.cache/vaglio`, or `$XDG_CACHE_HOME/vaglio`), so however
many panes are open, an open or missing pull request is asked for once every two minutes and a
merged or declined one every half hour; <kbd>r</kbd> forces a lookup. After a 429 from Bitbucket
every pane leaves it alone for ten minutes and keeps showing what it had.

A chat opens the same draft from the command line, with vaglio's token, which it never sees:

```sh
vaglio --create-pr ~/some/worktree --title "AB-123: what it does" --description "..."
```

It prints the pull request's link, or only that link when the branch already has one.

Where the pull request is looked up depends on the worktree's `origin`:

- **GitHub**: through [`gh`](https://cli.github.com), with its login (`gh auth login`).
- **Bitbucket**: through the REST API, with a token of vaglio's own: an Atlassian email and API
  token, from `VAGLIO_BITBUCKET_USER` and `VAGLIO_BITBUCKET_TOKEN`, or from the macOS Keychain
  item `vaglio-bitbucket`. Create the token at
  <https://id.atlassian.com/manage-profile/security/api-tokens> (*Create API token with
  scopes*, app Bitbucket, scopes `read:pullrequest:bitbucket`, `write:pullrequest:bitbucket`
  and `read:repository:bitbucket`, nothing else: the write scope is what creating a draft
  needs). Copy it, then store it straight from the clipboard and clear the clipboard:

  ```sh
  security add-generic-password -U -s vaglio-bitbucket -a you@example.com -w "$(pbpaste)"
  pbcopy < /dev/null
  ```

  Not with a bare `-w` and the prompt it opens: that prompt keeps only the first 128
  characters, an Atlassian token is longer, and the cut-down token fails with a 401. Your shell
  history keeps the literal `$(pbpaste)`, not the token.

  The token reaches `curl` on stdin, never on its command line. To try it without opening the
  pane, run `vaglio --check-token` inside any clone whose `origin` is on Bitbucket: it prints
  `token ok`, or why Bitbucket refused it (a 401 is a wrong email or token, a 403 names the
  missing scope). It also tries creating a pull request with an empty body, which Bitbucket
  refuses before creating anything: 400 means the token may create them, 403 that it may not. If a 403 names another scope, add that one, and nothing else.

## Telling the team

The **PR → team** button at the bottom right of the pane, or <kbd>s</kbd>, opens a popup with
a message about the open pull requests on screen, ready to post in the team's channel:

```
Rework checkout discounts:
- api: https://bitbucket.org/ws/api/pull-requests/128
- web: https://bitbucket.org/ws/web/pull-requests/57
```

The first line is the pull requests' titles without their ticket keys; every line can be edited
in place (arrows, <kbd>Alt</kbd>-arrows by word, a click moves the cursor). Closing the popup keeps
the edits for as long as the same pull requests are open. **Invia** (or <kbd>Ctrl-s</kbd>) posts
the message; <kbd>Ctrl-y</kbd> copies it instead. Without Slack set up, the button is **Copia testo**
and puts the message on the clipboard, to paste by hand.

To post, vaglio needs a Slack token of its own and the channel:

1. At <https://api.slack.com/apps>, *Create New App* → *From scratch*, in your workspace.
2. *OAuth & Permissions* → *User Token Scopes* → add `chat:write`, nothing else.
3. *Install to Workspace* (your admins may have to approve it), then copy the *User OAuth Token*
   (`xoxp-…`) and store it straight from the clipboard:

   ```sh
   security add-generic-password -U -s vaglio-slack -a slack -w "$(pbpaste)"
   pbcopy < /dev/null
   ```

4. Name the channel in the config, by id: in Slack, the channel's name → *Channel details*, at the
   bottom. A private channel answers only to its id, and only if you are in it.

   ```json
   "slack": { "channel": "C0123ABCD", "name": "my-team" }
   ```

The message goes out as you. An *incoming webhook* URL (`https://hooks.slack.com/services/…`,
from the app's *Incoming Webhooks* page) works in place of the token, stored the same way; it
posts in the channel picked when the webhook was made, under the app's name instead of yours.
`VAGLIO_SLACK_TOKEN` takes either. `vaglio --check-slack` tries the setup without posting
anything: it asks Slack who the token belongs to and whether it has `chat:write`, or sends the
webhook an empty message, which Slack refuses when the URL is good.

## Jira ticket

When the herdr workspace's name carries a ticket key (`AB-12 widget`), the title shows the
ticket's status next to it: grey while it is to do, blue in progress, green once done. The key
is underlined; a click on the title, or <kbd>t</kbd>, opens the ticket in the browser. The status
is asked for every two minutes, shared by every pane like the pull requests, and on <kbd>r</kbd>. Renaming the workspace in herdr shows within
a few seconds, key and status included.

It needs an Atlassian email and API token of its own, and the Jira site. Create the token at
<https://id.atlassian.com/manage-profile/security/api-tokens> (*Create API token with scopes*,
app Jira, scope `read:jira-work`, nothing else), copy it, and store it with the site as the
item's comment:

```sh
security add-generic-password -U -s vaglio-jira -a you@example.com -j your-company.atlassian.net -w "$(pbpaste)"
pbcopy < /dev/null
```

`VAGLIO_JIRA_USER`, `VAGLIO_JIRA_TOKEN` and `VAGLIO_JIRA_SITE` work too. A classic token without
scopes also does. `vaglio --check-jira AB-12` prints the ticket's status, or why Jira refused.

## Design documents

On the pane's bottom line, after back and forward and with **PR → team** on its right, **design doc** counts the design documents the chats of the
workspace have written: published artifacts, Notion pages, Claude Docs and Markdown files.
<kbd>Enter</kbd> on it lists them, newest first; <kbd>Enter</kbd> on one opens it where it
belongs, not in the terminal: a Notion page in the Notion app, an artifact or a Claude Doc in the
default browser, a Markdown file in VS Code (each falling back to the system default).
<kbd>c</kbd> copies its link or path.

The list is a state file next to the other two, one JSON object per line:

```
<state>/docs/<workspace id>
{"kind": "artifact", "title": "Model bake-off", "target": "https://claude.ai/code/artifact/…", "at": 1790259848}
```

`kind` is `artifact`, `notion`, `doc` or `md`; `target` is the URL or the absolute path. The
same document written again (the same Notion page or claude.ai artifact id, whatever the rest of
the URL, else the same target) keeps its first link and takes the newest title and time. A line
with `"update": true` is an edit or a rename: without a title it only moves a document already
listed to the top, so editing a page nobody listed adds nothing. In my setup a Claude Code
`PostToolUse` hook appends a line whenever a chat publishes an artifact, creates a Notion page or
a Claude Doc, or writes a `.md` file (memory, skills, `CLAUDE.md`, `README.md` and the like
excluded), and an update line when it edits or renames a Notion page or a Claude Doc, edits a
listed `.md` or moves it with `mv`. vaglio opens only what such a hook could have written: `https` links on
claude.ai or Notion, and `.md` files that still exist. The row shows inside herdr and in the
Claude desktop app (`<section id>.docs`).

## Review workspaces

`/pr-review` never hides the workspace's worktrees. Its pull request joins the list only for a
repo the workspace has no worktree in, since a workspace shows one checkout per repo: reviewing
the pull request written there changes nothing, and a workspace opened just to review shows that
pull request. While it is in the list, every title carries a yellow **REVIEW** badge:

```
 REVIEW  PR 128                                                    4 file
   api  feature/PROJ-42-checkout-rework                               +412 −35
   #128 MERGED  PROJ-42: rework checkout discounts
 › M src/checkout/cart.py                                               +48 −9
```

The hook saves what followed the command to another state file, and each new `/pr-review`
replaces it:

```
<state>/review/<workspace id>
```

vaglio reads it as a pull request link (Bitbucket `…/pull-requests/<id>` or GitHub
`…/pull/<n>`, whose branches it asks for with the same credentials as above), or else as the
first branch name it finds in the text (`feature/PROJ-42-checkout`, or a sentence naming one),
or else as a ticket key (`PROJ-42`): the branch carrying it, a worktree's first, then the most
recently committed `origin/` branch of any main checkout.
The worktree already on that branch wins, since it is what the reviewing chat reads; otherwise
it takes the repo's main checkout under `clones`, fetches the branch, and diffs
`origin/<branch>` against its merge base with the pull request's destination (or the
integration branch). The fetch is repeated every minute and on <kbd>r</kbd>, so new commits on
the pull request show up. A bare `/pr-review` reviews the current branch of the
`review_default` clone.

## Mouse

The wheel scrolls a diff three lines at a time, and moves the selection in the lists. A click
selects a file or a document, a second click on it opens it; a click on a pull request line opens
that pull request, and a click on the title the workspace's Jira ticket. A click on **PR → team**
opens the message for the team; in its popup, a click places the cursor or presses a button.

The **←** and **→** at the start of the bottom line are back and forward, for moving around
without the keyboard: **←** leaves a diff or the design documents list for the list, **→** returns
to the diff it left, at the same line (or to the documents list, on the same document). An arrow
with nowhere to go is drawn faint. They stand in for the mouse's side buttons, which the Claude
desktop app keeps for switching chats and never passes to its Terminal panel.

## Keys

No screen shows a key legend: the keys are these.

| Key | List | Diff |
|---|---|---|
| <kbd>j</kbd> / <kbd>k</kbd>, arrows | move | scroll a line |
| <kbd>Ctrl-d</kbd> / <kbd>Ctrl-u</kbd> | half page | half page |
| <kbd>Space</kbd> / <kbd>b</kbd> | | page down / up |
| <kbd>g</kbd> / <kbd>G</kbd> | first / last file | top / bottom |
| <kbd>Enter</kbd>, <kbd>l</kbd> | open the diff, or the design documents list | |
| <kbd>n</kbd> / <kbd>N</kbd> | | next / previous change |
| <kbd>f</kbd> | | whole file ↔ hunks only |
| <kbd>w</kbd> | | wrap long lines on / off |
| <kbd>]</kbd> / <kbd>[</kbd> | | next / previous file |
| <kbd>Esc</kbd>, <kbd>q</kbd>, <kbd>h</kbd> | | back to the list |
| <kbd>p</kbd> | open the pull request | open the pull request |
| <kbd>t</kbd> | open the Jira ticket the workspace is named after | same |
| <kbd>s</kbd> | the message for the team about the open pull requests | same |
| <kbd>c</kbd> | copy the file's path, relative to its worktree | same |
| <kbd>r</kbd> | refresh now, pull requests included | |
| <kbd>q</kbd> | quit | |

A diff opens on the whole file, scrolled to its first change; <kbd>f</kbd> narrows it to the
hunks with three lines of context.

## How it draws

- **git** does the diffing (`git diff -M <merge-base>`, `--no-index` for new files), so renames,
  your ignore rules and your git config behave as usual. External diff drivers and textconv
  are switched off, so the output is always a plain unified diff.
- **[syntect](https://github.com/trishume/syntect)** with the extra syntaxes from
  [two-face](https://github.com/CosmicHorrorDev/two-face) colours the code, the same stack
  [delta](https://github.com/dandavison/delta) uses, with the GitHub theme on a light terminal
  and One Half Dark on a dark one. Each hunk
  is highlighted as two streams, the old file and the new one, so a deleted line never
  confuses the parser state of the lines around it.
- **[similar](https://github.com/mitsuhiko/similar)** finds the changed words. A deleted line is
  paired with the added line that resembles it most, not simply the next one, and a pair that
  shares too little stays plain red and green instead of turning into a wall of emphasis.
- **[ratatui](https://ratatui.rs)** draws it, in the colours of the Claude desktop app, light
  or dark. In the app's Terminal panel vaglio follows the app's theme (and macOS when that is
  "system"), switching while it runs; anywhere else it is dark. `VAGLIO_THEME=light|dark`
  forces one. Every text colour clears a 4.5:1 contrast on its background, the minimum the
  app's Terminal enforces by shifting any colour below it.

## Development

```sh
cargo run -- ~/some/worktree
cargo build --release
```

`vaglio --snapshot 100x30 KEYS [PATH...]` renders one frame after replaying `KEYS` (a newline
is <kbd>Enter</kbd>, `~` is <kbd>Esc</kbd>) and prints it with ANSI colours. It is handy for
checking the drawing without a terminal, or from a script:

```sh
vaglio --snapshot 90x24 $'jj\n' ~/some/worktree            # open the third file
vaglio --snapshot 90x24 $'\nfn' ~/some/worktree | less -R   # hunks only, second change
```

| File | Does |
|---|---|
| `src/source.rs` | which worktrees to show: arguments, the herdr workspace list, the desktop chat's Section, or the current repo |
| `src/claude_app.rs` | the Claude desktop app: the chat on screen and the Section it is filed under |
| `src/config.rs` | where the worktrees, the main checkouts and the state files live |
| `src/git.rs` | changed files and per-file diffs |
| `src/diff.rs` | parses a unified diff into rows: line numbers, syntax colours, changed words |
| `src/theme.rs` | the light and dark palettes, and which one the terminal shows |
| `src/pr.rs` | the pull request of a branch, on Bitbucket or GitHub |
| `src/cache.rs` | the Bitbucket, GitHub and Jira answers every vaglio on the machine shares |
| `src/announce.rs` | the message for the team: drafted from the open pull requests, edited in a popup |
| `src/editor.rs` | the popup's text box: editing keys, word wrap, clicks |
| `src/slack.rs` | posting to a Slack channel, with a user token or a webhook |
| `src/jira.rs` | the status of the ticket the workspace is named after |
| `src/docs.rs` | the workspace's design documents, and opening each in its own app |
| `src/worker.rs` | background thread: file watcher, refresh timer, pull request cache |
| `src/app.rs` | what is on screen and how keys move it |
| `src/ui.rs` | drawing |

