//! The keybinding registry: one source of truth for both the footer hints and
//! the help panel.
//!
//! Every binding is declared once, as `const` data, with a short footer label
//! and a longer help description. `draw_footer` and `draw_help` both read from
//! here, so the two surfaces cannot drift apart the way the old pair of
//! hardcoded lists did.

use super::app::{Tab, View};

/// One key and what it does.
///
/// `short` is the footer label; `None` keeps the binding out of the footer,
/// where width is scarce, while still documenting it in the help panel. `long`
/// is the help panel's description.
pub struct Binding {
    pub key: &'static str,
    pub short: Option<&'static str>,
    pub long: &'static str,
}

/// Shorthand for a binding that appears in both the footer and the help panel.
const fn both(key: &'static str, short: &'static str, long: &'static str) -> Binding {
    Binding {
        key,
        short: Some(short),
        long,
    }
}

/// Shorthand for a binding the footer has no room for.
const fn help_only(key: &'static str, long: &'static str) -> Binding {
    Binding {
        key,
        short: None,
        long,
    }
}

/// A titled group of bindings within a help tab, plus any trailing prose that
/// isn't a keybinding (the status-code legend, the cherry-pick explanation).
pub struct Section {
    pub heading: &'static str,
    pub bindings: &'static [Binding],
    pub notes: &'static [&'static str],
}

/// The tabs of the help panel. `Basics` is both the landing tab for views with
/// no help of their own and the home of the global keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpTab {
    Basics,
    Worktrees,
    Branches,
    Changes,
    Commits,
    Conflicts,
}

impl HelpTab {
    pub const ALL: [HelpTab; 6] = [
        HelpTab::Basics,
        HelpTab::Worktrees,
        HelpTab::Branches,
        HelpTab::Changes,
        HelpTab::Commits,
        HelpTab::Conflicts,
    ];

    pub fn title(self) -> &'static str {
        match self {
            HelpTab::Basics => "Basics",
            HelpTab::Worktrees => "Worktrees",
            HelpTab::Branches => "Branches",
            HelpTab::Changes => "Changes",
            HelpTab::Commits => "Commits",
            HelpTab::Conflicts => "Conflicts",
        }
    }

    /// The next tab, wrapping at the end.
    pub fn next(self) -> HelpTab {
        let i = Self::ALL.iter().position(|t| *t == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    /// The previous tab, wrapping at the start.
    pub fn prev(self) -> HelpTab {
        let i = Self::ALL.iter().position(|t| *t == self).unwrap_or(0);
        Self::ALL[(i + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    /// The help tab that documents what the user is currently looking at, so
    /// opening help lands on the relevant page instead of a fixed one. Views
    /// with no help of their own (dialogs, wizards, confirmations) fall back to
    /// `Basics`.
    ///
    /// `resolving` is whether the changes pane is currently showing the conflict
    /// resolver, which replaces the file list and diff wherever that pane is
    /// drawn (the Changes tab, or the three-panel bottom region).
    pub fn for_view(view: &View, tab: Tab, resolving: bool) -> HelpTab {
        match view {
            View::List if resolving => HelpTab::Conflicts,
            View::List => match tab {
                Tab::Worktrees => HelpTab::Worktrees,
                Tab::Branches => HelpTab::Branches,
                Tab::Changes | Tab::Stash => HelpTab::Changes,
                Tab::Settings => HelpTab::Basics,
            },
            View::Commit { .. } | View::Stash { .. } => HelpTab::Changes,
            View::BranchCommits { .. }
            | View::CherryPick { .. }
            | View::Log { .. }
            | View::CommitDiff { .. }
            | View::StashDiff { .. } => HelpTab::Commits,
            View::MergePick { .. } | View::RebasePick { .. } => HelpTab::Branches,
            View::MoveChanges { .. } => HelpTab::Worktrees,
            View::OpenCommand { .. } => HelpTab::Worktrees,
            View::StashTarget { .. } => HelpTab::Changes,
            View::StashApply { .. } => HelpTab::Worktrees,
            _ => HelpTab::Basics,
        }
    }
}

/// The sections shown on a help tab.
pub fn sections(tab: HelpTab) -> &'static [Section] {
    match tab {
        HelpTab::Basics => BASICS_SECTIONS,
        HelpTab::Worktrees => WORKTREES_SECTIONS,
        HelpTab::Branches => BRANCHES_SECTIONS,
        HelpTab::Changes => CHANGES_SECTIONS,
        HelpTab::Commits => COMMITS_SECTIONS,
        HelpTab::Conflicts => CONFLICTS_SECTIONS,
    }
}

// ---------------------------------------------------------------------------
// Bindings. The footer also renders these directly, so the order here is the
// order the hints appear in.
// ---------------------------------------------------------------------------

pub const GLOBAL: &[Binding] = &[
    help_only("⇥ Tab", "cycle the 5 tabs (⇧Tab to go back)"),
    help_only("?", "help for whatever you're looking at"),
    help_only(
        "mouse",
        "click a tab to switch to it, or a row to select it; the wheel scrolls",
    ),
    help_only("F1", "the same help, but works while typing too"),
    help_only("r", "refresh"),
    help_only("q", "quit, or step back out of a sub-view"),
    help_only("Esc", "cancel or close the current dialog"),
];

pub const WORKTREES: &[Binding] = &[
    both("⇥", "tabs", "cycle the 5 tabs (⇧Tab to go back)"),
    help_only("↑/↓ or j/k", "select worktree"),
    both(
        "Enter",
        "changes",
        "browse changes per file (diff, stash, revert)",
    ),
    help_only(
        "⇧↑/⇧↓",
        "scroll the changed-file list below (or mouse wheel over it)",
    ),
    help_only(
        "click",
        "a tab switches to it; a changed file opens it on the Changes tab",
    ),
    help_only(
        "click a path",
        "copy it: the worktree path in the header, or any row's PATH cell",
    ),
    both("n", "new", "new worktree (new branch or existing branch)"),
    both(
        "b",
        "switch branch",
        "switch the selected worktree to another branch (local or remote), or type a new name to create one",
    ),
    help_only(
        "u",
        "update: refresh the default branch, then merge it in (or fast-forward if already on it)",
    ),
    both(
        "c",
        "commit",
        "commit (pick files, all selected by default)",
    ),
    both(
        "o",
        "open",
        "pick a configured open_command to run for the selected worktree; the picker previews each command with {path}, {name}, {branch}, and {status} filled in, and prompts for a one-off when none is set",
    ),
    help_only("e", "same as o: run a configured open_command"),
    both(
        "s",
        "stash",
        "stash the selected worktree's changes without leaving the tab: tick the files to include and add an optional message",
    ),
    both(
        "⇧S",
        "apply stash",
        "pick any stash in the repo and apply it to the selected worktree (the stash is kept)",
    ),
    help_only(
        "m",
        "move the worktree's uncommitted changes into another worktree",
    ),
    both("p", "pull", "pull (fast-forward) the worktree"),
    both("⇧P", "push", "push the worktree"),
    help_only(
        "t",
        "change which remote branch the worktree's branch tracks, or stop tracking",
    ),
    help_only("f", "fetch all remotes"),
    both("l", "log", "commit log"),
    both(
        "d",
        "delete",
        "delete worktree (folder, or folder + branch)",
    ),
    help_only(
        "⇧R",
        "rename the worktree (renames its branch and moves the folder)",
    ),
    both(
        "x",
        "resolve",
        "open the conflict resolver for a worktree with unmerged files, or one stopped mid-merge/rebase/cherry-pick; this is the way back in after leaving the resolver with q",
    ),
    help_only(
        "⇧U",
        "discard all local changes in the worktree (tracked files reset to HEAD, untracked files removed)",
    ),
    help_only("r", "refresh the list"),
    both("?", "help", "show this help"),
    both("q", "quit", "quit"),
];

/// Footer hints for the three-panel Worktrees layout while the worktree list
/// holds the focus. The full worktree keys still apply (see `WORKTREES`); this
/// only re-labels what the panels below the list do.
pub const WORKTREES_THREE_PANEL: &[Binding] = &[
    both("⇥", "tabs", "cycle the tabs (⇧Tab to go back)"),
    help_only("↑/↓ or j/k", "select worktree"),
    both(
        "Enter",
        "panel below",
        "focus the changed-file panel (or commit list when clean)",
    ),
    both("⇧↑/⇧↓", "scroll diff", "scroll the diff (or J/K)"),
    help_only(
        "click a path",
        "copy it: the header path, a row's PATH cell, or the branch name on \
         the commits panel's title",
    ),
    both("n", "new", "new worktree (new branch or existing branch)"),
    both(
        "c",
        "commit",
        "commit (pick files, all selected by default)",
    ),
    both("?", "help", "show this help"),
    both("q", "quit", "quit"),
];

/// Footer hints for the three-panel Worktrees layout while the changed-file
/// panel holds the focus: the Changes-tab keys, except that q/Esc go back to
/// the worktree list instead of quitting.
pub const WORKTREE_FILES: &[Binding] = &[
    help_only("↑/↓ or j/k", "move the file cursor"),
    both("⇧↑/⇧↓", "scroll diff", "scroll the diff (or J/K)"),
    both("Enter", "open", "open the file in your default app"),
    both("Space", "mark", "mark a file (or folder) for commit"),
    both("c", "commit", "commit the marked files"),
    both(
        "u",
        "revert file",
        "discard the selected file's uncommitted changes",
    ),
    both(
        "d",
        "delete file",
        "delete the selected file from the worktree",
    ),
    help_only(
        "h/l or ←/→",
        "collapse or expand the folder under the cursor (Enter toggles it)",
    ),
    both("q/Esc", "worktrees", "focus the worktree list again"),
    help_only(
        "f/b/m/n/x",
        "worktree commands the file keymap doesn't bind (fetch, switch \
         branch, move changes, new, resolve conflicts) still work from here; \
         deleting the worktree itself is only offered from the list above, so \
         d here can never mean more than the one file",
    ),
];

/// Footer hints for the three-panel Worktrees layout while the bottom panel
/// shows commits for a clean worktree (BranchCommits-style navigation).
pub const WORKTREE_COMMITS: &[Binding] = &[
    help_only("↑/↓ or j/k", "move the commit cursor"),
    both(
        "Enter / v / →",
        "browse files",
        "view the highlighted commit's changed files and diffs",
    ),
    both(
        "t",
        "tree/flat",
        "switch between the commit tree and a flat list",
    ),
    both("p/⇧P", "pull/push", "pull or push the worktree's branch"),
    both("f", "fetch", "fetch from the remote"),
    both(
        "u",
        "undo commit",
        "undo the highlighted commit: revert it (a new commit that reverses it, safe on a pushed branch), reset the branch back to it keeping or discarding the changes, or uncommit it so its changes become uncommitted work",
    ),
    both(
        "c",
        "commit",
        "commit (pick files, all selected by default)",
    ),
    both("q/Esc", "worktrees", "focus the worktree list again"),
    help_only(
        "n/d/r/b/l/m/s",
        "every other worktree-list key works from here too (see the \
         Worktrees section)",
    ),
];

pub const BRANCHES: &[Binding] = &[
    both("⇥", "tabs", "cycle the 5 tabs (⇧Tab to go back)"),
    help_only("↑/↓ or j/k", "select branch"),
    both("Enter", "commits", "view the branch's commits"),
    help_only("m", "merge the branch into a worktree of your choosing"),
    help_only("b", "rebase a worktree of your choosing onto the branch"),
    both(
        "c",
        "check out in a worktree",
        "check the branch out in a new worktree",
    ),
    both(
        "n",
        "new branch (no worktree)",
        "create a branch only (no worktree)",
    ),
    both(
        "f",
        "fetch",
        "fetch all remotes (refreshes every ahead/behind)",
    ),
    both("p", "pull", "fast-forward the branch onto its upstream"),
    both(
        "u",
        "upstream",
        "change which remote branch this one tracks, or stop tracking",
    ),
    both(
        "d",
        "delete",
        "delete the selected branch — locally, or locally and on its remote",
    ),
    both(
        "a",
        "archive",
        "hide the branch from this list without deleting it",
    ),
    both("v", "view archived", "show or hide archived branches"),
    both("⇧R", "rename", "rename the selected branch"),
    both("?", "help", "show this help"),
    both("q", "quit", "quit"),
];

pub const DIFF: &[Binding] = &[
    help_only("↑/↓ or j/k", "move the file cursor"),
    help_only(
        "⇧↑/⇧↓ or J/K",
        "scroll the diff vertically (or mouse wheel)",
    ),
    help_only("⇧←/⇧→ or H/L", "scroll the diff horizontally"),
    help_only("←/→ or h/l", "collapse/expand the folder"),
    both(
        "Enter",
        "open",
        "open the file in your default app (or toggle the folder)",
    ),
    help_only("double-click", "same as Enter on the clicked row"),
    help_only(
        "click the path",
        "copy the diff panel's file path: choose relative or full (r/f)",
    ),
    both("Space", "mark", "mark a file (or folder) for commit"),
    help_only("a", "mark or unmark every file"),
    both("c", "commit", "commit the marked files"),
    both("p", "pull", "pull (fast-forward) this worktree"),
    both("⇧P", "push", "push this worktree"),
    both("s", "stash file", "stash the highlighted file (asks for a stash name first)"),
    both("⇧S", "stash marked", "stash every marked file"),
    both(
        "u",
        "undo changes",
        "revert the file to its last committed state",
    ),
    both("d", "delete", "delete the file from the worktree"),
    both(
        "⇧U",
        "discard all",
        "discard every uncommitted change in the worktree",
    ),
    both(
        "i",
        "ignore",
        "add the file, a glob, or a typed pattern to .gitignore",
    ),
    both("t", "tree/flat", "toggle folder tree vs. flat file list"),
    both("?", "help", "show this help"),
    both("q", "back", "back to the worktrees list"),
];

pub const COMMIT_FILES: &[Binding] = &[
    both("↑/↓", "file", "move the file cursor"),
    both("Space", "toggle", "include or exclude the highlighted file"),
    both("a", "all/none", "include or exclude every file"),
    both("Tab", "message", "jump to the commit message"),
    both("Enter", "commit", "commit the included files"),
    both("Esc", "cancel", "cancel without committing"),
];

/// The stash dialog's file list, the commit dialog's checklist with the stash
/// wording: unticking a file leaves it in the working tree.
pub const STASH_FILES: &[Binding] = &[
    both("↑/↓", "file", "move the file cursor"),
    both("Space", "toggle", "include or exclude the highlighted file"),
    both("a", "all/none", "include or exclude every file"),
    both("Tab", "message", "jump to the stash message"),
    both("Enter", "stash", "stash the included files"),
    both("Esc", "cancel", "cancel without stashing"),
];

pub const STASH_LIST: &[Binding] = &[
    both("↑/↓", "select", "select a stash entry"),
    both(
        "Enter",
        "browse",
        "browse the files and diffs in the selected stash",
    ),
    both(
        "s",
        "stash",
        "stash the worktree's current changes: tick the files to include and add an optional message",
    ),
    both(
        "p",
        "pop",
        "pick a worktree to pop the selected stash into (apply, then drop)",
    ),
    both(
        "a",
        "apply",
        "pick a worktree to apply the selected stash into, keeping it",
    ),
    both("d", "delete", "delete (drop) the selected stash"),
    both("q", "quit", "quit"),
];

pub const SETTINGS: &[Binding] = &[
    both(
        "↑/↓",
        "select",
        "move between settings and the check-for-updates row",
    ),
    both(
        "Enter",
        "edit/run",
        "edit or cycle the selected setting (writes immediately), or check for updates",
    ),
    help_only(
        "Space",
        "cycle auto_update_check, diff_theme, or worktrees_layout on those rows (writes immediately)",
    ),
    help_only(
        "branches_refresh_mins",
        "Enter edits how many minutes the Branches tab keeps its list before refreshing (default 10; saved globally)",
    ),
    help_only(
        "open_command",
        "Enter opens a list editor: ↑/↓ move, Enter edits the selected command, a adds one, d removes one, g saves that command globally (offered in every repo) instead of in this repo's .wtm.toml, t switches it between running in the background and taking over this terminal (wtm closes), Enter on [ done ] writes the list, Esc discards the edits",
    ),
    help_only(
        "setup.copy",
        "Enter opens a list editor: ↑/↓ move, Enter edits the selected file, a adds one, d removes one, Enter on [ done ] writes the list, Esc discards the edits",
    ),
    help_only(
        "setup.run",
        "Enter opens a list editor: ↑/↓ move, Enter edits the selected command, a adds one, d removes one, Enter on [ done ] writes the list, Esc discards the edits",
    ),
    both("q", "quit", "quit"),
];

/// The worktree's own commit log (`l` from the Worktrees tab).
pub const WORKTREE_LOG: &[Binding] = &[
    both("↑/↓ or j/k", "commit", "move the commit cursor"),
    both(
        "Enter",
        "browse files",
        "browse the commit's changed files and diffs",
    ),
    both(
        "t",
        "tree/flat",
        "switch between the commit tree and a flat list",
    ),
    both(
        "u",
        "undo commit",
        "undo the highlighted commit: revert it (a new commit that reverses it, leaving history and any push intact) reset the branch back to it, choosing whether the dropped commits' changes stay in your working tree, or uncommit it so its changes become uncommitted work",
    ),
    both("g", "top", "jump to the newest commit"),
    both("q", "back", "back to the worktree list"),
];

pub const BRANCH_COMMITS: &[Binding] = &[
    both("↑/↓", "select", "move the commit cursor"),
    both("Space", "mark commit", "mark a commit for cherry-pick"),
    both("a", "all/none", "mark or unmark every commit"),
    both(
        "Enter / v / →",
        "browse files",
        "view the highlighted commit's changed files and diffs",
    ),
    both(
        "p",
        "cherry-pick",
        "cherry-pick marked commits (or the highlighted one) into a worktree",
    ),
    both(
        "t",
        "tree/flat",
        "switch between the commit tree and a flat list",
    ),
    both("?", "help", "show this help"),
    both("q", "back", "back to the branches list"),
];

pub const COMMIT_DIFF: &[Binding] = &[
    both(
        "↑/↓ or j/k",
        "file",
        "move between the commit's changed files",
    ),
    help_only(
        "⇧↑/⇧↓ or J/K",
        "scroll the diff vertically (or mouse wheel)",
    ),
    help_only("⇧←/⇧→ or H/L", "scroll the diff horizontally"),
    help_only("←/→ or h/l", "collapse/expand the folder (Enter toggles)"),
    both("t", "tree/flat", "toggle folder tree vs. flat file list"),
    both(
        "u",
        "undo commit",
        "undo this commit: revert it (a new commit that reverses it, safe on a pushed branch) or reset the branch back to it, keeping or discarding the changes",
    ),
    both("?", "help", "show this help"),
    both("q", "back", "back to the commit list"),
];

pub const RESOLVER: &[Binding] = &[
    both("←/→", "file", "move between conflicted files"),
    both(
        "↑/↓",
        "hunk",
        "move between hunks in the file; on the first or last hunk they scroll \
         the pane instead, so a hunk taller than the screen still reads to the \
         end",
    ),
    help_only(
        "⇧↑/⇧↓, ⇧J/⇧K, PgUp/PgDn, g/⇧G, wheel",
        "scroll the hunk pane on its own, leaving the cursor where it is",
    ),
    both(
        "o/t",
        "ours/theirs",
        "keep ours / theirs for the hunk (each hunk names both sides and the \
         branch each came from — mid-rebase they are swapped, so \"theirs\" is \
         your own commit)",
    ),
    help_only(
        "click",
        "on a wide enough pane each hunk is drawn as THEIRS ▶ FINAL ◀ OURS, \
         with FINAL showing the text that will actually be written; clicking \
         either side column takes it, and clicking a hunk moves the cursor \
         there",
    ),
    both(
        "b/⇧B",
        "both",
        "keep both sides of the hunk (ours first / theirs first)",
    ),
    both(
        "⇧O/⇧T",
        "whole file",
        "take the whole file from ours / theirs",
    ),
    both(
        "e",
        "edit",
        "edit the whole file, full screen, with the cursor on the hunk you are \
         looking at; line numbers on the left, scrolls in every direction \
         (arrows, PgUp/PgDn, or the wheel), Ctrl+S saves to disk and re-reads \
         it, Esc discards. With conflict_editor set, opens the file in that \
         editor instead and re-reads it afterwards",
    ),
    both(
        "⇧E",
        "edit file",
        "the same full-screen editor, opened at the top of the file, for fixes \
         the per-hunk choices can't express (interleaving both sides, tidying \
         an import list); Ctrl+S saves to disk and re-reads it, Esc discards",
    ),
    both(
        "w",
        "stage",
        "save the file, and stage it as resolved once every hunk is decided",
    ),
    both(
        "a",
        "keep on disk",
        "mark the file resolved using exactly what is on disk — for a conflict \
         you fixed in your own editor",
    ),
    both(
        "r",
        "reload",
        "re-read the conflicts from disk, picking up changes made outside wtm",
    ),
    help_only(
        "s",
        "skip the commit a rebase stopped on, discarding its changes",
    ),
    both("c", "complete", "finish the merge/rebase/cherry-pick"),
    both("x", "abort", "abort the merge/rebase/cherry-pick"),
    help_only("?", "show this help"),
    both(
        "q",
        "back",
        "back to the worktree list — the operation stays in progress, and this \
         worktree's changes pane is still the resolver, so Enter on it walks \
         straight back in where you left off",
    ),
];

// ---------------------------------------------------------------------------
// Sections per tab.
// ---------------------------------------------------------------------------

const BASICS_SECTIONS: &[Section] = &[
    Section {
        heading: "keys that work everywhere",
        bindings: GLOBAL,
        notes: &[],
    },
    Section {
        heading: "settings tab  (Tab)",
        bindings: SETTINGS,
        notes: &[
            "edits write to .wtm.toml (and the global config for UI prefs) as soon as you change a row; Esc cancels an in-progress text edit.",
            "auto_update_check, diff_theme, worktrees_layout, and branches_refresh_mins are saved in the global config, so they apply to every repo.",
            "open_command, setup.copy, and setup.run are each a list; Enter opens the editor and [ done ] writes it. o shows open_command expanded ({path}, {name}, {branch}, {status}) in a picker.",
        ],
    },
    Section {
        heading: "changes view status codes  (col 1 = staged · col 2 = working tree)",
        bindings: &[],
        notes: &[
            "M modified · A added · D deleted · R renamed · C copied",
            "?? untracked · UU conflict (both sides changed)",
            "e.g.  ' M' edited, unstaged · 'M ' staged · 'MM' staged + more edits · 'A ' new file staged",
        ],
    },
];

const WORKTREES_SECTIONS: &[Section] = &[
    Section {
        heading: "worktrees tab",
        bindings: WORKTREES,
        notes: &[
            "with worktrees_layout set to three_panel (Settings tab), Enter focuses the",
            "changed-file panel below the list instead of opening the Changes tab; see below.",
        ],
    },
    Section {
        heading: "worktrees tab — three-panel layout  (worktrees_layout = three_panel, list focused)",
        bindings: WORKTREES_THREE_PANEL,
        notes: &[
            "the Changes tab is hidden in this layout; its files and diff live in the",
            "panel below the worktree list instead. A clean worktree shows that",
            "branch's commit list there instead of an empty changes pane.",
        ],
    },
    Section {
        heading: "changed-file panel  (three-panel layout, after Enter)",
        bindings: WORKTREE_FILES,
        notes: &["q or Esc returns focus to the worktree list; it doesn't quit from here."],
    },
    Section {
        heading: "commit list  (three-panel layout, clean worktree, after Enter)",
        bindings: WORKTREE_COMMITS,
        notes: &[
            "same rows as Branches → Enter on a branch; Enter opens the commit's files.",
            "q or Esc returns focus to the worktree list.",
        ],
    },
];

const BRANCHES_SECTIONS: &[Section] = &[Section {
    heading: "branches tab",
    bindings: BRANCHES,
    notes: &[],
}];

const CHANGES_SECTIONS: &[Section] = &[
    Section {
        heading: "changes (diff) view  (Worktrees tab → Enter)",
        bindings: DIFF,
        notes: &[],
    },
    Section {
        heading: "commit dialog  (c)",
        bindings: COMMIT_FILES,
        notes: &[
            "while typing the message, F1 opens this help ('?' types a '?')",
            "a folder rename with only one side marked asks whether to include the other side.",
        ],
    },
    Section {
        heading: "stash dialog  (s on the worktree list or the stash tab)",
        bindings: STASH_FILES,
        notes: &[
            "every changed file starts ticked; unticking one leaves it in the",
            "working tree instead of stashing it.",
        ],
    },
    Section {
        heading: "stash tab  (s)",
        bindings: STASH_LIST,
        notes: &[
            "stashes are shared across the whole repo, not tied to one worktree;",
            "apply/pop always ask which worktree to apply into.",
        ],
    },
];

const COMMITS_SECTIONS: &[Section] = &[
    Section {
        heading: "commits view  (Branches tab → Enter)",
        bindings: BRANCH_COMMITS,
        notes: &[
            "cherry-pick: pick a target worktree, then choose to commit",
            "directly (keeping the messages) or just load the changes.",
        ],
    },
    Section {
        heading: "worktree log  (Worktrees tab → l)",
        bindings: WORKTREE_LOG,
        notes: &[
            "the same commit list the three-panel layout shows below a clean",
            "worktree, and the same keys.",
        ],
    },
    Section {
        heading: "commit browser  (log or commits → Enter/v)",
        bindings: COMMIT_DIFF,
        notes: &[
            "read-only: browse the files a commit changed and their diffs.",
            "the log view (worktree 'l') opens it with Enter.",
        ],
    },
];

const CONFLICTS_SECTIONS: &[Section] = &[Section {
    heading: "conflict resolver  (the changes pane of a conflicted worktree)",
    bindings: RESOLVER,
    notes: &[
        "A worktree with unmerged files has no ordinary changes view: the \
         resolver takes the place of the file list and diff until the \
         conflicts are settled, then the pane hands itself back with commit \
         and the rest.",
        "So there is nothing to get lost outside of. Open that worktree's \
         changes (Enter on the Worktrees tab, or the ⚠ Changes tab) and you \
         are back where you left off. `x` on the Worktrees tab is the same \
         door, and also picks up a rebase you started in a terminal.",
    ],
}];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_has_content() {
        for tab in HelpTab::ALL {
            let secs = sections(tab);
            assert!(!secs.is_empty(), "{} has no sections", tab.title());
            for s in secs {
                assert!(
                    !s.bindings.is_empty() || !s.notes.is_empty(),
                    "{} / {} is empty",
                    tab.title(),
                    s.heading
                );
            }
        }
    }

    #[test]
    fn tabs_cycle_both_ways() {
        assert_eq!(HelpTab::Basics.next(), HelpTab::Worktrees);
        assert_eq!(HelpTab::Basics.prev(), HelpTab::Conflicts);
        assert_eq!(HelpTab::Conflicts.next(), HelpTab::Basics);
        // Round trip through every tab lands back where it started.
        let mut t = HelpTab::Basics;
        for _ in 0..HelpTab::ALL.len() {
            t = t.next();
        }
        assert_eq!(t, HelpTab::Basics);
    }
}
