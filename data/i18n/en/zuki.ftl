# @locale en
#
# zuki — reference catalog (all other locales must contain the same keys).
# Conventions:
#   - keys are namespaced by feature: y-ready, y-fileinfo-title-one, ...
#   - select expressions receive locale-independent tags (e.g. $verb =
#     "copy" | "move" | "trash" | "delete"); the translation decides the
#     wording; `*` marks the default variant
#   - select expressions are multi-line (newline after `->` is mandatory);
#     plural counts are inlined into the message or use the y-count-*
#     messages (called directly from Rust)

# ---------------------------------------------------------------------------
# Counts (shared messages)
# ---------------------------------------------------------------------------

y-count-file =
    { $n ->
        [one] 1 file
        *[other] { $n } files
    }

y-count-directory =
    { $n ->
        [one] 1 directory
        *[other] { $n } directories
    }

y-count-symlink =
    { $n ->
        [one] 1 symlink
        *[other] { $n } symlinks
    }

y-count-other =
    { $n ->
        [one] 1 other
        *[other] { $n } others
    }

# ---------------------------------------------------------------------------
# Status line (core reducer + window)
# ---------------------------------------------------------------------------

y-ready = Ready

y-loading = Loading { $path } …

y-opening = Opening { $name } …

y-open-with = Open { $name } with …

y-extracting = Extracting { $name } …

y-nothing-to-open = Nothing to open

y-use-enter-folders = Use Enter to open folders

y-nothing-to-extract = Nothing to extract

y-nothing-to-paste = Nothing to paste

y-nothing-to-rename = Nothing to rename

y-nothing-to-remove = Nothing to remove

y-nothing-to-restore = Nothing to restore

y-jump-newest-none = No entries with a modification time

y-nothing-to-compress = Nothing to compress

y-nothing-to-copy = Nothing to copy

y-shell-prompt = $ { $command }

y-shell = shell

y-compress = Compress

y-compressing =
    Compressing { $n ->
        [one] 1 item
        *[other] { $n } items
    } → { $target }

y-info-one = Info: { $name }

y-info-many =
    Info: { $n ->
        [one] 1 entry
        *[other] { $n } entries
    }

y-hidden-shown = Hidden files shown

y-hidden-hidden = Hidden files hidden

y-sorted =
    Sorted by { $by ->
        *[name] name
        [extension] extension
        [modified] modified
        [size] size
    } ({ $order ->
        *[asc] ascending
        [desc] descending
    })

y-yanked =
    Yanked { $n ->
        [one] 1 item
        *[other] { $n } items
    }

y-cut =
    Cut { $n ->
        [one] 1 item
        *[other] { $n } items
    }

y-copied =
    Copied { $n ->
        [one] 1 entry
        *[other] { $n } entries
    } to the clipboard

y-pasting =
    { $verb ->
        *[copy] Copying
        [move] Moving
    } { $n ->
        [one] 1 item
        *[other] { $n } items
    } → { $dst }

y-removing =
    { $verb ->
        *[trash] Trashing
        [delete] Permanently deleting
    } { $n ->
        [one] 1 item
        *[other] { $n } items
    } …

y-restoring =
    Restoring { $n ->
        [one] 1 item
        *[other] { $n } items
    } …

y-invalid-name = Invalid name

y-no-parent = Root has no parent

y-renaming = Renaming to { $name } …

y-remove-needs-confirm = Remove requires confirmation

y-empty-trash-needs-confirm = Emptying the trash requires confirmation

y-emptying-trash = Emptying the trash …

y-trash-empty = Trash is already empty

y-trash-unavailable = Trash unavailable

y-normal-mode = Normal mode

y-visual-mode = Visual mode

y-empty-directory = Empty directory

y-selection-cleared = Selection cleared

y-selected-one = 1 selected

y-selected = { $n } selected

y-entries =
    { $n ->
        [one] 1 entry
        *[other] { $n } entries
    }

y-found = Found: { $name }

y-not-found = Not found: { $query }

y-no-active-find = No active find

y-no-more-matches = No more matches for: { $query }

y-tab = Tab { $n }

y-tab-trash = Trash

y-load-error = { $path }: { $message }

y-find-cancelled = Find cancelled

y-filtered = { $visible } of { $total } entries (filtered)

y-filter-cleared = Filter cleared

y-cancelled = Cancelled: { $label }

y-sequence-cancelled = Sequence cancelled

y-not-implemented = Not implemented: { $action }

y-no-binding = No binding for { $chord }

y-create-cancelled = Create cancelled: empty name

y-rename-cancelled = Rename cancelled: empty name

y-cannot-open = Cannot open { $path }: { $message }

y-no-selection = No selection

y-folder = folder

y-entries-loaded = … { $n } entries loaded

y-tag-selected = [SELECTED { $n }]

y-tag-visual = [VISUAL { $lo }..{ $hi }]

# ---------------------------------------------------------------------------
# Dialogs
# ---------------------------------------------------------------------------

y-remove-heading =
    { $mode ->
        *[trash] { $n ->
            [one] Trash 1 item?
            *[other] Trash { $n } items?
        }
        [delete] { $n ->
            [one] Permanently delete 1 item?
            *[other] Permanently delete { $n } items?
        }
    }

y-remove-more = … and { $n } more

y-response-cancel = Cancel

y-response-ok = OK

y-response-trash = Trash

y-response-delete = Permanently delete

y-response-empty = Empty trash

y-empty-trash-heading = Empty trash?

y-empty-trash-body =
    { $n ->
        [one] 1 item
        *[other] { $n } items
    } will be permanently deleted.

y-create-title = Create

y-create-subtitle = Name (ends with / for directory)

y-rename-title = Rename

y-rename-subtitle = New name

y-open-with-title = Open with …

y-open-with-none = No apps registered for this file type

y-open-with-default = { $name } (default)

y-search-content-title = Search content — rg

y-search-content-placeholder = search file contents …

y-search-files-title = Search files — fd

y-search-files-placeholder = search filenames …

y-no-matches = no matches

y-searching = searching …

y-search-line = { $name } —  line { $line }

y-tool-failed = { $tool } failed: { $error }

y-jump-title = Jump to — file/directory in cwd

y-jump-placeholder = filter files/dirs in cwd …

y-zoxide-title = zoxide — Jump to directory

y-zoxide-placeholder = zoxide query …

y-zoxide-more = … { $n } more (kept typing to narrow)

y-jump-type-hint = Type to search zoxide database

y-jump-empty-db = No directories in zoxide database yet

y-jump-no-matches = No matching directories

y-jump-walking = walking cwd …

y-jump-walking-files = no files yet — walker still scanning

y-jump-no-match = no match

y-fileinfo-title-one = File info — { $name }

y-fileinfo-title-many = File info — { $n } entries

y-fileinfo-load-error = Info could not be loaded: { $message }

y-mime = MIME

y-launch-failed = Launch failed: { $error }

y-spawn-failed = spawn failed: { $error }

# ---------------------------------------------------------------------------
# Tasks and toasts (worker results)
# ---------------------------------------------------------------------------

y-task-rename = Rename { $from } → { $to }

y-renamed = Renamed to { $path }

y-rename-failed = Cannot rename { $from }: { $error }

y-task-create = Create { $name }

y-created =
    { $kind ->
        *[dir] Created directory
        [file] Created file
    } { $path }

y-create-failed = Cannot create { $path }: { $error }

y-task-copy-move =
    { $verb ->
        *[copy] Copy
        [move] Move
    } { $n ->
        [one] 1 item
        *[other] { $n } items
    } → { $dst }

y-task-compress =
    Compress { $n ->
        [one] 1 item
        *[other] { $n } items
    } → { $target }

y-compressed = Created { $target } ({ $size })

y-compress-failed = Cannot compress: { $error }

y-task-extract = Extract { $name }

y-extracted = Extracted to { $target }

y-extract-failed = Cannot extract { $path }: { $error }

y-task-remove =
    { $mode ->
        *[trash] Trash
        [delete] Delete
    } { $n ->
        [one] 1 item
        *[other] { $n } items
    }

y-task-restore =
    Restore { $n ->
        [one] 1 item
        *[other] { $n } items
    }

y-restored =
    Restored { $n ->
        [one] 1 item
        *[other] { $n } items
    } to { $target }

y-task-empty-trash = Empty trash

y-empty-trash-done = Trash emptied

y-op-done =
    { $verb ->
        *[copy] Copied
        [move] Moved
        [trash] Trashed
        [delete] Deleted
        [restore] Restored
    } { $n ->
        [one] 1 item
        *[other] { $n } items
    }

y-op-partial =
    { $verb ->
        *[copy] Copied
        [move] Moved
        [trash] Trashed
        [delete] Deleted
        [restore] Restored
    } { $done }/{ $total } — { $first }

y-op-more = (+{ $n } more)

y-tasks-title = Tasks

y-no-tasks = No tasks

y-tasks-summary = { $running } running · { $total } total

y-esc-cancel = Esc to cancel

# ---------------------------------------------------------------------------
# Toolbar / tooltips
# ---------------------------------------------------------------------------

y-tooltip-back = Back (H)

y-tooltip-forward = Forward (L)

y-tooltip-reload = Reload

y-tooltip-hidden = Toggle hidden files (.)

y-tooltip-parent = Parent directory — click to jump

y-tooltip-close-tab = Close tab (C-c)

y-tooltip-new-tab = New tab (t t)

y-tooltip-location = Current directory (Ctrl+L to edit)

# ---------------------------------------------------------------------------
# Inline prompt placeholders
# ---------------------------------------------------------------------------

y-prompt-find = Find pattern …

y-prompt-filter = Filter pattern …

y-prompt-tab = Tab name (empty = auto) …

y-prompt-shell = shell command (empty = cancel) …

y-prompt-compress = archive name (empty = cancel) …

y-prompt-pattern = Pattern …

y-prompt-location = Type a path …

# ---------------------------------------------------------------------------
# File info dialog
# ---------------------------------------------------------------------------

y-fi-type = Type

y-fi-type-value = { $name } — { $kind }

y-fi-link-target = Link target

y-fi-target-type = Target type

y-fi-target = Target

y-fi-dangling = dangling (target missing)

y-fi-mode = Mode

y-fi-owner = Owner

y-fi-group = Group

y-fi-entries = Entries

y-fi-unreadable = unreadable

y-fi-unreadable-row = Unreadable

y-fi-size = Size

y-fi-modified = Modified

y-fi-created = Created

y-fi-hard-links = Hard links

y-fi-inode = Inode

y-fi-path = Path

y-fi-of-which = Of which

y-fi-total-size = Total size

y-fi-missing = { $n } missing

y-kind-directory = directory

y-kind-file = file

y-kind-symlink = symlink

y-kind-other = other

# ---------------------------------------------------------------------------
# Preview subtitles
# ---------------------------------------------------------------------------

y-preview-error = error

y-preview-not-regular = not a regular file

y-preview-loading = Loading …

y-preview-output-truncated = output truncated

y-preview-display-truncated = … preview truncated for display (see worker limits)

y-preview-empty-file = (empty file)

y-preview-json = JSON · { $size }

y-preview-text = { $lang } · { $size }

y-preview-text-truncated = { $lang } · truncated · { $size }

y-preview-compressed = { $lang } · { $codec } · { $size }

y-preview-compressed-truncated = { $lang } · { $codec } · truncated · { $size }

y-preview-directory =
    directory · { $n ->
        [one] 1 entry
        *[other] { $n } entries
    }

y-preview-directory-capped = directory · { $n }+ entries

y-preview-archive =
    archive · { $n ->
        [one] 1 entry
        *[other] { $n } entries
    }

y-preview-archive-capped = … more entries (capped at { $n })

y-preview-binary = binary · { $size }

y-preview-pdf = pdf · page { $page } · { $width }×{ $height } · { $size }

y-preview-pdf-paged = pdf · page { $page } of { $pages } · { $width }×{ $height } · { $size }

y-preview-office = { $format } · page { $page } · { $size }

y-preview-office-paged = { $format } · page { $page } of { $pages } · { $size }

y-preview-image = { $format } · { $width }×{ $height } · { $size }

y-preview-video = { $format } · { $duration } · { $width }×{ $height } · { $size }

y-preview-video-noduration = { $format } · { $width }×{ $height } · { $size }

y-preview-audio = { $format } · { $duration } · { $size }

y-preview-audio-noduration = { $format } · { $size }

y-preview-font = font · { $family } · { $size }

# ---------------------------------------------------------------------------
# Filesystem errors (OpError)
# ---------------------------------------------------------------------------

y-err-io = io: { $message }

y-err-read-directory = cannot read directory: { $message }

y-err-not-directory = path is not a directory: { $path }

y-err-target-exists = target exists: { $path }

y-err-missing-name = missing file name: { $path }

y-err-not-archive = not an archive: { $name }

y-err-cannot-compress-as = cannot compress as { $name }

y-err-not-single-file = not a single-file format: { $name }

y-err-tool-failed = { $program } failed ({ $detail })

y-err-empty-sources = empty source list

y-err-archive-is-source = the archive is one of the sources: { $name }

y-err-source-name-dash = source name starting with "-" is not supported: { $name }

y-err-unsafe-archive-entry = unsafe archive entry: { $entry }

y-err-trash-unavailable = trash unavailable, { $error }

y-err-into-itself = cannot copy or move a folder into itself: { $path }

y-err-special-file = special file not copied (FIFO, socket or device): { $path }

y-err-trash-failed = cannot move to trash ({ $error }) — nothing was deleted; use D to delete permanently

y-about-menu = About Zuki
y-about-license = MIT License
y-tooltip-about = Open the about dialog
y-about-comments = A native GTK4/libadwaita file manager with a yazi workflow.

y-help-title = Keybindings
y-help-custom = custom
y-help-ctx-mgr = Keybindings
y-help-ctx-tasks = Task manager
y-help-ctx-spot = Spotlight
y-help-ctx-pick = Pick
y-help-ctx-input = Input
y-help-ctx-confirm = Confirm
y-help-ctx-cmp = Compare
y-help-ctx-help = Help

# Context menu (right click / Shift+F10)
y-ctx-open = Open
y-ctx-open-with = Open With…
y-ctx-extract = Extract Here
y-ctx-copy = Copy
y-ctx-cut = Cut
y-ctx-paste = Paste
y-ctx-rename = Rename…
y-ctx-compress = Compress…
y-ctx-copy-path = Copy Path
y-ctx-info = File Info
y-ctx-trash = Move to Trash…
y-ctx-delete = Delete Permanently…
y-ctx-restore = Restore
y-ctx-new = New File or Folder…
y-ctx-show-hidden = Show Hidden Files
y-ctx-hide-hidden = Hide Hidden Files
y-ctx-empty-trash = Empty Trash…

# Status bar facts (marked size, free space)
y-status-marked-size = { $size } selected{ $folders ->
    [0] {""}
    [one] {" "}(+ { $folders } folder)
   *[other] {" "}(+ { $folders } folders)
}

y-status-free = { $size } free

# Startup configuration problems
y-config-problems = { $n ->
    [one] Configuration problem
   *[other] { $n } configuration problems
}: { $first }

y-config-unknown-key = config.toml: unknown key “{ $key }” (ignored)

y-config-unreadable = config.toml could not be read, using defaults: { $error }
