//! UI smoke test support (`--smoke-ms`, `--smoke-keys`): the key
//! injector and the `zuki-smoke:` state report.
//!
//! Moved out of `window.rs` unchanged (first step of splitting that
//! file). It is a child module of `window`, so it reaches the
//! controller's private fields without making them public.

use super::*;

/// Installs the smoke machinery: the report + quit timer after
/// `smoke_ms`, and one timed injection per key in `smoke_keys`.
pub(super) fn install(
    app: &adw::Application,
    controller: &Rc<RefCell<Controller>>,
    smoke_ms: Option<u64>,
    smoke_keys: Vec<KeyEvent>,
) {
    if let Some(millis) = smoke_ms {
        let app = app.clone();
        let controller = Rc::downgrade(controller);
        glib::timeout_add_local_once(Duration::from_millis(millis), move || {
            if let Some(controller) = controller.upgrade() {
                controller.borrow().smoke_report();
            }
            app.quit();
        });
    }

    for (index, event) in smoke_keys.into_iter().enumerate() {
        let controller = Rc::downgrade(controller);
        // Shift+character (e.g. `<S-7>` on a DE layout for '/'): GDK would in
        // reality deliver the shifted keyval '/' plus SHIFT. We simulate:
        // if the character can be "reached" via Shift, send the shifted
        // character plus the SHIFT modifier directly — as a real
        // keyboard would do it.
        let (keyval_raw, modifiers) = match event {
            KeyEvent {
                key: Key::Char(c),
                mods,
            } if mods.contains(Modifiers::SHIFT) && c.is_ascii_digit() => {
                // Layout-independent digit→shifted-character table (common in DE/US).
                let shifted = match c {
                    '1' => '!',
                    '2' => '"',
                    '3' => '$',
                    '4' => '$',
                    '5' => '%',
                    '6' => '&',
                    '7' => '/',
                    '8' => '(',
                    '9' => ')',
                    '0' => '=',
                    _ => c,
                };
                (shifted as u32, mods_to_gdk(mods))
            }
            _ => (to_keyval(event), mods_to_gdk(event.mods)),
        };
        // SAFETY: `to_keyval` returns a valid `GDK_KEY_*` keyval;
        // `Key` is only a newtype around exactly this value.
        let keyval = unsafe { gdk::Key::from_glib(keyval_raw) };
        // Larger interval so reloads between sequential
        // bindings (e.g. y → l → p) can kick in.
        let delay = Duration::from_millis(350 + index as u64 * 450);
        glib::timeout_add_local_once(delay, move || {
            let Some(controller_lock) = controller.upgrade() else {
                return;
            };
            // Catch the search-dialog-specific case BEFORE the general
            // "dialog_open + Enter → AlertDialog default" rule kicks in —
            // otherwise a search Enter would never get its hit.
            let search_active = controller_lock
                .try_borrow()
                .map(|c| c.active_search.is_some())
                .unwrap_or(false);
            // Zoxide prompt open? Its keys are injected the same way
            // (the prompt's own EventControllerKey never sees them).
            let zoxide_active = controller_lock
                .try_borrow()
                .map(|c| c.zoxide_dialog.is_some())
                .unwrap_or(false);
            // Jump prompt open? Same injection treatment (the prompt's
            // own EventControllerKey never sees the smoke keys either).
            let jump_active = controller_lock
                .try_borrow()
                .map(|c| c.jump_dialog.is_some())
                .unwrap_or(false);
            // Path prompt open (rename `r` / create)? Same injection
            // treatment: characters type the new name, Enter runs the
            // prompt's confirm closure, Esc closes.
            let path_active = controller_lock
                .try_borrow()
                .map(|c| c.path_prompt.is_some())
                .unwrap_or(false);
            // File-info dialog (`i`) open? Then Esc/Enter/w close
            // the dialog. Catch before the general "dialog_open + Enter" rule,
            // otherwise `confirm_active_take_and_choose_default`
            // would eat the Enter (the remove-confirm handles are None then,
            // nothing visible would happen — the dialog would stay open).
            let fileinfo_active = controller_lock
                .try_borrow()
                .map(|c| c.active_fileinfo.is_some())
                .unwrap_or(false);
            // Context menu open? The popover's own keyboard navigation
            // never sees injected keys: Esc closes it, a digit 1–9
            // activates the n-th offered item through the real
            // `win.ctx-run` action (smoke-only shortcut).
            let context = controller_lock.try_borrow().ok().and_then(|c| {
                c.context_menu.as_ref().map(|h| {
                    (
                        h.popover.clone(),
                        h.sections
                            .iter()
                            .flatten()
                            .map(|cmd| cmd.id())
                            .collect::<Vec<_>>(),
                        c.window.clone(),
                    )
                })
            });
            if let Some((popover, ids, window)) = context {
                let digit = keyval
                    .to_unicode()
                    .and_then(|ch| ch.to_digit(10))
                    .filter(|d| (1..=9).contains(d));
                if keyval == gdk::Key::Escape {
                    glib::idle_add_local_once(move || popover.popdown());
                } else if let Some(id) = digit.and_then(|d| ids.get(d as usize - 1)).copied() {
                    glib::idle_add_local_once(move || {
                        popover.popdown();
                        let _ = gtk::prelude::WidgetExt::activate_action(
                            &window,
                            "win.ctx-run",
                            Some(&id.to_variant()),
                        );
                    });
                }
                return;
            }
            // Help screen (`~`) open? Then Esc closes the dialog and
            // <C-n>/<C-p> scroll it (Emacs convention). The dialog's
            // own handlers never see the injected keys, so route both
            // explicitly (via idle, so the `connect_closed` cleanup
            // can `try_borrow_mut`).
            let help_active = controller_lock
                .try_borrow()
                .map(|c| c.help_dialog.is_some())
                .unwrap_or(false);
            if help_active && keyval == gdk::Key::Escape {
                let dialog = controller_lock
                    .try_borrow()
                    .ok()
                    .and_then(|c| c.help_dialog.clone());
                if let Some(dialog) = dialog {
                    glib::idle_add_local_once(move || {
                        dialog.close();
                    });
                }
                return;
            }
            // <C-n>/<C-p> (Emacs) and j/k + J/K (Vi/shifted) scroll the list.
            let help_scroll_key = {
                let ctrl = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
                (matches!(keyval, gdk::Key::n | gdk::Key::p) && ctrl)
                    || (matches!(
                        keyval,
                        gdk::Key::j | gdk::Key::k | gdk::Key::J | gdk::Key::K
                    ) && !ctrl)
            };
            if help_active && help_scroll_key {
                let adj = controller_lock
                    .try_borrow()
                    .ok()
                    .and_then(|c| c.help_scroll_adj.clone());
                let delta = if matches!(keyval, gdk::Key::n | gdk::Key::j | gdk::Key::J) {
                    HELP_SCROLL_STEP
                } else {
                    -HELP_SCROLL_STEP
                };
                if let Some(adj) = adj {
                    glib::idle_add_local_once(move || {
                        let max = (adj.upper() - adj.page_size()).max(0.0);
                        adj.set_value((adj.value() + delta).clamp(0.0, max));
                    });
                }
                return;
            }
            if fileinfo_active
                && (keyval == gdk::Key::Escape
                    || keyval == gdk::Key::Return
                    || keyval == gdk::Key::KP_Enter
                    || keyval == gdk::Key::ISO_Enter
                    || keyval == gdk::Key::w)
            {
                // Don't hold a borrow_mut: close fires `closed` synchronously,
                // whose cleanup needs try_borrow_mut on the same RefCell.
                let handles = controller_lock
                    .try_borrow()
                    .ok()
                    .and_then(|c| c.active_fileinfo.clone());
                if let Some(handles) = handles {
                    let dialog = handles.dialog.clone();
                    glib::idle_add_local_once(move || {
                        dialog.close();
                    });
                }
                return;
            }
            // Modal dialog (remove/confirm/etc.) open + Enter? Then the
            // default response is meant — smoke does not inject into the
            // real input system, so we route Enter directly to the dialog.
            let dialog_open = controller_lock
                .try_borrow()
                .map(|c| {
                    c.open_dialogs > 0
                        && c.active_search.is_none()
                        && c.active_fileinfo.is_none()
                        && c.zoxide_dialog.is_none()
                        && c.jump_dialog.is_none()
                        && c.path_prompt.is_none()
                })
                .unwrap_or(false);
            if dialog_open
                && (keyval == gdk::Key::Return
                    || keyval == gdk::Key::KP_Enter
                    || keyval == gdk::Key::ISO_Enter)
            {
                // Find the topmost visible modal alert dialog and
                // activate its default response ("remove" for the remove
                // confirm, otherwise the default in general). List toplevels
                // from the front and filter: adw::AlertDialog is no gtk::Window, but
                // ChoiceDialog/AlertDialog sit as adw::Dialog/WL
                // ahead — we deliberately hand the alert dialog of the
                // remove confirm its own object in the controller that
                // is easier to grab.
                let mut ctl = controller_lock.borrow_mut();
                ctl.confirm_active_take_and_choose_default();
                return;
            }
            // Inline prompt open? Then smoke keys go to the entry (simulates
            // real typing); only when it is closed does handle_key apply again.
            let prompt_open = controller_lock
                .try_borrow()
                .map(|c| c.inline_prompt.is_open())
                .unwrap_or(false);
            // Search dialog open? (set above). Then smoke keys go to its
            // handles (Esc → close; characters → into the query entry; Enter →
            // row activation via Action::SearchSelect). The EventControllerKey
            // in the dialog never sees the smoke keys because we
            // inject directly.
            if search_active {
                // No borrow_mut on the controller here! Otherwise
                // try_borrow_mut() in the connect_closed callback would fail (the
                // same RefCell, synchronous signal) and the dialog would remain
                // counted in state. We clone the handles and dispatch
                // the actual action via idle_add after the borrow
                // release.
                let handles = controller_lock
                    .try_borrow()
                    .ok()
                    .and_then(|c| c.active_search.clone());
                let Some(handles) = handles else {
                    return;
                };
                match keyval {
                    gdk::Key::Escape => {
                        let dialog = handles.dialog.clone();
                        glib::idle_add_local_once(move || {
                            dialog.close();
                        });
                        return;
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                        let row = handles
                            .list
                            .selected_row()
                            .or_else(|| handles.list.row_at_index(0));
                        let mut sel: Option<(std::path::PathBuf, bool)> = None;
                        if let Some(row) = row {
                            let hits_g = handles.hits.borrow();
                            if let Some(hit) = hits_g.get(row.index() as usize) {
                                sel = Some((hit.path.clone(), hit.path.is_dir()));
                            }
                        }
                        let dialog = handles.dialog.clone();
                        if let Some((path, is_dir)) = sel {
                            glib::idle_add_local_once(move || {
                                dialog.close();
                                // Dispatch AFTER close — the closed callback must
                                // release the controller first.
                                if let Some(lock) = controller.upgrade()
                                    && let Ok(mut c) = lock.try_borrow_mut()
                                {
                                    c.dispatch_noteless(Action::SearchSelect { path, is_dir });
                                }
                            });
                        } else {
                            glib::idle_add_local_once(move || {
                                dialog.close();
                            });
                        }
                        return;
                    }
                    gdk::Key::BackSpace => {
                        let entry = handles.entry.clone();
                        if entry.selection_bounds().is_some() {
                            entry.delete_selection();
                        } else {
                            let pos = entry.position();
                            if pos > 0 {
                                entry.delete_text(pos - 1, pos);
                                entry.set_position(pos - 1);
                            }
                        }
                        return;
                    }
                    _ => {
                        if let Some(c) = keyval.to_unicode()
                            && !c.is_control()
                        {
                            let entry = handles.entry.clone();
                            if entry.selection_bounds().is_some() {
                                entry.delete_selection();
                            }
                            // Keep the cursor right after the inserted character (like
                            // real typing); jumping to the end appended later keys after
                            // a preselected extension (`r` + `new` gave `n.txtew`).
                            let mut pos = entry.position();
                            entry.insert_text(&c.to_string(), &mut pos);
                            entry.set_position(pos);
                        }
                        return;
                    }
                }
            }
            // Zoxide prompt open? Then smoke keys go to its entry like
            // a real session: Esc closes, Enter jumps to the selected
            // hit (or the first row), characters type the query.
            if zoxide_active {
                let (zdialog, zentry, zlist, zresults) = controller_lock
                    .try_borrow()
                    .ok()
                    .map(|c| {
                        (
                            c.zoxide_dialog.clone(),
                            c.zoxide_entry.clone(),
                            c.zoxide_list.clone(),
                            c.zoxide_results.clone(),
                        )
                    })
                    .unwrap_or((None, None, None, Rc::new(RefCell::new(Vec::new()))));
                let Some(zdialog) = zdialog else {
                    return;
                };
                match keyval {
                    gdk::Key::Escape => {
                        glib::idle_add_local_once(move || {
                            zdialog.close();
                        });
                        return;
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                        // Mirror the prompt's own Enter handler: the
                        // selected row, or the first row when nothing
                        // is selected.
                        let path = zlist
                            .as_ref()
                            .and_then(|l| l.selected_row().or_else(|| l.row_at_index(0)))
                            .and_then(|row| {
                                zresults
                                    .borrow()
                                    .get(row.index() as usize)
                                    .map(|e| PathBuf::from(e.path.clone()))
                            });
                        glib::idle_add_local_once(move || {
                            zdialog.close();
                            // Dispatch AFTER close — the closed callback's
                            // cleanup must release the controller first.
                            if let Some(lock) = controller.upgrade()
                                && let Ok(mut this) = lock.try_borrow_mut()
                                && let Some(path) = path
                            {
                                this.dispatch_noteless(Action::ZoxideJump(path));
                            }
                        });
                        return;
                    }
                    gdk::Key::BackSpace => {
                        let Some(entry) = zentry else {
                            return;
                        };
                        if entry.selection_bounds().is_some() {
                            entry.delete_selection();
                        } else {
                            let pos = entry.position();
                            if pos > 0 {
                                entry.delete_text(pos - 1, pos);
                                entry.set_position(pos - 1);
                            }
                        }
                        return;
                    }
                    _ => {
                        if let Some(entry) = zentry
                            && let Some(c) = keyval.to_unicode()
                            && !c.is_control()
                        {
                            if entry.selection_bounds().is_some() {
                                entry.delete_selection();
                            }
                            // Keep the cursor right after the inserted character (like
                            // real typing); jumping to the end appended later keys after
                            // a preselected extension (`r` + `new` gave `n.txtew`).
                            let mut pos = entry.position();
                            entry.insert_text(&c.to_string(), &mut pos);
                            entry.set_position(pos);
                        }
                        return;
                    }
                }
            }
            // Jump prompt open? Inject like the zoxide prompt: Esc
            // closes, Enter activates the selected (or first) row,
            // characters type the filter query.
            if jump_active {
                let (jdialog, jentry, jlist) = controller_lock
                    .try_borrow()
                    .ok()
                    .map(|c| {
                        (
                            c.jump_dialog.clone(),
                            c.jump_entry.clone(),
                            c.jump_list.clone(),
                        )
                    })
                    .unwrap_or((None, None, None));
                let Some(jdialog) = jdialog else {
                    return;
                };
                match keyval {
                    gdk::Key::Escape => {
                        glib::idle_add_local_once(move || {
                            jdialog.close();
                        });
                        return;
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                        // The row-activated handler resolves the path
                        // and dispatches Action::JumpTo — the prompt's
                        // real Enter path (row.activate() emits the
                        // list's row-activated signal without needing
                        // real focus).
                        let row = jlist
                            .as_ref()
                            .and_then(|l| l.selected_row().or_else(|| l.row_at_index(0)));
                        if let Some(row) = row {
                            row.activate();
                        }
                        return;
                    }
                    gdk::Key::BackSpace => {
                        let Some(entry) = jentry else {
                            return;
                        };
                        if entry.selection_bounds().is_some() {
                            entry.delete_selection();
                        } else {
                            let pos = entry.position();
                            if pos > 0 {
                                entry.delete_text(pos - 1, pos);
                                entry.set_position(pos - 1);
                            }
                        }
                        return;
                    }
                    _ => {
                        if let Some(entry) = jentry
                            && let Some(c) = keyval.to_unicode()
                            && !c.is_control()
                        {
                            if entry.selection_bounds().is_some() {
                                entry.delete_selection();
                            }
                            // Keep the cursor right after the inserted character (like
                            // real typing); jumping to the end appended later keys after
                            // a preselected extension (`r` + `new` gave `n.txtew`).
                            let mut pos = entry.position();
                            entry.insert_text(&c.to_string(), &mut pos);
                            entry.set_position(pos);
                        }
                        return;
                    }
                }
            }
            // Path prompt open (rename `r` / create)? Inject like the
            // zoxide prompt: Esc closes, Enter runs the prompt's
            // confirm closure (its real Enter path), characters type
            // the new name.
            if path_active {
                let (ppdialog, pentry) = controller_lock
                    .try_borrow()
                    .ok()
                    .and_then(|c| c.path_prompt.clone())
                    .map(|h| (Some(h.dialog), Some(h.entry)))
                    .unwrap_or((None, None));
                let Some(ppdialog) = ppdialog else {
                    return;
                };
                match keyval {
                    gdk::Key::Escape => {
                        glib::idle_add_local_once(move || {
                            ppdialog.close();
                        });
                        return;
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => {
                        // The prompt's real confirm closure (the one the
                        // entry's activate handler calls) — `entry.activate()`
                        // is unreliable in smoke (focus/context dependency).
                        if let Some(h) = controller_lock
                            .try_borrow()
                            .ok()
                            .and_then(|c| c.path_prompt.clone())
                        {
                            let text = h.entry.text().to_string();
                            let confirm = h.confirm;
                            glib::idle_add_local_once(move || {
                                ppdialog.close();
                                // Dispatch AFTER close — the closed
                                // callback must release the controller
                                // first.
                                if let Some(lock) = controller.upgrade()
                                    && let Ok(mut this) = lock.try_borrow_mut()
                                {
                                    confirm(&mut this, text);
                                }
                            });
                        }
                        return;
                    }
                    gdk::Key::BackSpace => {
                        let Some(entry) = pentry else {
                            return;
                        };
                        if entry.selection_bounds().is_some() {
                            entry.delete_selection();
                        } else {
                            let pos = entry.position();
                            if pos > 0 {
                                entry.delete_text(pos - 1, pos);
                                entry.set_position(pos - 1);
                            }
                        }
                        return;
                    }
                    _ => {
                        if let Some(entry) = pentry
                            && let Some(c) = keyval.to_unicode()
                            && !c.is_control()
                        {
                            if entry.selection_bounds().is_some() {
                                entry.delete_selection();
                            }
                            // Keep the cursor right after the inserted character (like
                            // real typing); jumping to the end appended later keys after
                            // a preselected extension (`r` + `new` gave `n.txtew`).
                            let mut pos = entry.position();
                            entry.insert_text(&c.to_string(), &mut pos);
                            entry.set_position(pos);
                        }
                        return;
                    }
                }
            }
            if prompt_open {
                let entry = controller_lock.borrow().inline_prompt.entry().clone();
                if keyval == gdk::Key::Escape {
                    let mut ctl = controller_lock.borrow_mut();
                    let kind = ctl.inline_prompt_kind;
                    ctl.inline_prompt.close();
                    match kind {
                        PromptKind::FindForward | PromptKind::FindPrevious => {
                            ctl.state.find_last = None;
                            ctl.set_status(t0("y-find-cancelled"));
                        }
                        PromptKind::Filter => {
                            ctl.dispatch_noteless(Action::Filter { query: None });
                            ctl.refresh_list();
                            ctl.request_preview();
                            ctl.set_status(t0("y-filter-cleared"));
                        }
                        // Rename cancel in smoke: commit nothing.
                        PromptKind::TabRename => {}
                        // Shell cancel in smoke: execute nothing.
                        PromptKind::Shell => {}
                        // Compress cancel in smoke: execute nothing.
                        PromptKind::Compress => {}
                    }
                    ctl.list_pages[ctl.active_page].view.grab_focus();
                    return;
                }
                if keyval == gdk::Key::Return
                    || keyval == gdk::Key::KP_Enter
                    || keyval == gdk::Key::ISO_Enter
                {
                    // entry.activate() does not work reliably in the smoke test
                    // (focus/context dependency). Close directly —
                    // but first trigger the same effect as the real
                    // activate handler: rename commits the text.
                    let mut ctl = controller_lock.borrow_mut();
                    if ctl.inline_prompt_kind == PromptKind::TabRename {
                        let name = entry.text().to_string();
                        ctl.dispatch_noteless(Action::TabRenameCommit(name));
                    }
                    if ctl.inline_prompt_kind == PromptKind::Shell {
                        let command = entry.text().to_string();
                        if !command.trim().is_empty() {
                            ctl.dispatch_noteless(Action::Shell { command });
                        }
                    }
                    if ctl.inline_prompt_kind == PromptKind::Compress {
                        let name = entry.text().to_string();
                        if !name.trim().is_empty() {
                            let archive = PathBuf::from(name.trim());
                            ctl.dispatch_noteless(Action::Compress { archive });
                        }
                    }
                    ctl.inline_prompt.close();
                    ctl.list_pages[ctl.active_page].view.grab_focus();
                    return;
                }
                // Simulate backspace: delete the selection, otherwise the character
                // before the cursor. That covers scenarios like "rename field
                // empty + Enter = auto title" in smoke.
                if keyval == gdk::Key::BackSpace {
                    if entry.selection_bounds().is_some() {
                        entry.delete_selection();
                    } else {
                        let pos = entry.position();
                        if pos > 0 {
                            entry.delete_text(pos - 1, pos);
                            entry.set_position(pos - 1);
                        }
                    }
                    return;
                }
                if let Some(c) = keyval.to_unicode()
                    && !c.is_control()
                {
                    // Like real typing: an existing selection
                    // is replaced by the first character (rename prompt
                    // opens preselected).
                    if entry.selection_bounds().is_some() {
                        entry.delete_selection();
                    }
                    // Keep the cursor right after the inserted character (like
                    // real typing); jumping to the end appended later keys after
                    // a preselected extension (`r` + `new` gave `n.txtew`).
                    let mut pos = entry.position();
                    entry.insert_text(&c.to_string(), &mut pos);
                    entry.set_position(pos);
                }
                return;
            }
            let mut ctl = controller_lock.borrow_mut();
            ctl.handle_key(keyval, modifiers);
        });
    }
}

impl Controller {
    /// Prints a compact state summary for UI smoke tests.
    fn smoke_report(&self) {
        let selected = self
            .state
            .current()
            .map(|entry| entry.name.as_str())
            .unwrap_or("<none>");
        // Additional selection visibility in smoke: count and list of the
        // selected basenames (keep it short).
        let sel_count = self.state.selected.len();
        let sel_names: Vec<String> = self
            .state
            .selected
            .iter()
            .take(3)
            .filter_map(|&i| self.state.entries.get(i).map(|e| e.name.clone()))
            .collect();
        let sel_preview = if sel_names.len() < sel_count {
            format!("{}…", sel_names.join("+"))
        } else {
            sel_names.join("+")
        };
        // Icon preference list of the cursor entry (most specific first);
        // which one is drawn depends on the icon theme.
        let cursor_icon = self
            .state
            .current()
            .map(|entry| icon_names(entry).join(","))
            .unwrap_or_else(|| "<none>".into());
        // Help screen: how many bindings the dialog renders (the LOADED
        // keymap — defaults + yazi import + the user's own keymap) and
        // how many of them are user-originated (non-preset source).
        // Noop bindings (yazi unbinds) are not shown and not counted.
        let (help_bindings, help_custom) = self.keymap.keymap.bindings.values().flatten().fold(
            (0usize, 0usize),
            |(total, custom), binding| {
                if binding.is_noop() {
                    return (total, custom);
                }
                let custom = custom + usize::from(!matches!(binding.source, BindingSource::Preset));
                (total + 1, custom)
            },
        );
        // Help dialog scroll position (0 = top); `<none>` while the
        // dialog is closed. Smoke-assertable proof for <C-n>/<C-p>.
        let help_scroll = self
            .help_scroll_adj
            .as_ref()
            .map(|adj| format!("{:.0}", adj.value()))
            .unwrap_or_else(|| "<none>".into());
        // Symlink target of the cursor entry (smoke check for the
        // `name -> target` listing display); `<none>` if not a symlink.
        let cursor_target = self
            .state
            .current()
            .and_then(|entry| entry.symlink_target.clone())
            .unwrap_or_else(|| "<none>".into());
        let preview_title = self.preview_title.text();
        let preview_subtitle = self.preview_subtitle.text();
        let preview_bytes = self.preview_buffer.char_count();
        let parent_cursor = self
            .parent_selected_name()
            .unwrap_or_else(|| "<none>".into());
        // File-info dialog (`i`): which entries are open (the name
        // for a single one, "N entries" for several) + how many rows
        // are filled (the placeholder counts as 1 row "…").
        let (fileinfo, fileinfo_rows) = match &self.active_fileinfo {
            Some(h) => {
                let mut n = 0u32;
                let mut child = h.rows_box.first_child();
                while let Some(c) = child {
                    n += 1;
                    child = c.next_sibling();
                }
                let name = if h.paths.len() == 1 {
                    h.paths[0]
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| h.paths[0].display().to_string())
                } else {
                    format!("{} entries", h.paths.len())
                };
                (name, n)
            }
            None => ("<none>".into(), 0u32),
        };
        let columns = format!(
            "{}/{}/{}",
            self.parent_view
                .parent()
                .map(|widget| widget.width())
                .unwrap_or(0),
            self.current_page()
                .view
                .parent()
                .map(|widget| widget.width())
                .unwrap_or(0),
            self.preview_stack.width()
        );
        eprintln!(
            "zuki-smoke: cwd={} parent_entries={} parent_cursor={} columns={} entries={} visible={} scroll={} filter={:?} cursor={} cursor_target={} selected={} sel_count={} sel={:?} hidden={} sort={:?}-{:?} status={:?} which_key={} which_key_entries={} prompt={} prompt_text={:?} preview={:?} ({}) highlight={} highlight_scheme={} page={:?} preview_scroll={} pdf_page={} preview_refreshes={} office_preview={} chars={} tabs={} active_tab={} tab_title={:?} tasks_open={} tasks={} tasks_running={} fileinfo={} fileinfo_rows={} dialogs_open={} config_problems={} status_info={:?} context_menu={} context_items={} help_bindings={} help_custom={} help_scroll={} noop_reloads={} icon={} location={:?} location_focus={} backend={} version={} clipboard={:?}",
            self.state.cwd.display(),
            self.parent_store.n_items(),
            parent_cursor,
            columns,
            self.state.entries.len(),
            self.state.visible_len(),
            self.current_page().scroll.vadjustment().value(),
            self.state.filter_query.as_deref().unwrap_or(""),
            self.state.cursor,
            cursor_target,
            selected,
            sel_count,
            sel_preview,
            self.state.show_hidden,
            self.state.sort_by,
            self.state.sort_order,
            self.state.status.text(),
            self.which_key.is_shown(),
            self.which_key.entry_count(),
            if self.inline_prompt.is_open() {
                match self.inline_prompt_kind {
                    PromptKind::FindForward => "find-fwd",
                    PromptKind::FindPrevious => "find-prev",
                    PromptKind::Filter => "filter",
                    PromptKind::TabRename => "tab-rename",
                    PromptKind::Shell => "shell",
                    PromptKind::Compress => "compress",
                }
            } else {
                "<none>"
            },
            if self.inline_prompt.is_open() {
                self.inline_prompt.entry().text().to_string()
            } else {
                String::new()
            },
            preview_title.as_str(),
            preview_subtitle.as_str(),
            // Which GtkSourceView language highlights the preview
            // ("none" = plain text) — smoke-checkable proof that the
            // language was actually applied to the buffer.
            self.preview_language.as_deref().unwrap_or("none"),
            // The style scheme that paints the preview's background —
            // empty when no scheme resolved (plain default).
            self.preview_scheme.as_deref().unwrap_or("<none>"),
            self.preview_stack.visible_child_name().as_deref(),
            // Text-preview scroll offset (yazi `seek` smoke check);
            // `<none>` on the image page (nothing to scroll).
            self.preview_view
                .vadjustment()
                .map(|adj| format!("{:.0}", adj.value()))
                .filter(|_| { self.preview_stack.visible_child_name().as_deref() == Some("text") })
                .unwrap_or_else(|| "<none>".into()),
            // PDF page position (`page/pages`, yazi `seek` smoke check);
            // `<none>` when the preview is not a PDF.
            self.preview_pdf
                .map(|pdf| match pdf.pages {
                    Some(pages) => format!("{}/{}", pdf.page, pages),
                    None => format!("{}/?", pdf.page),
                })
                .unwrap_or_else(|| "<none>".into()),
            self.preview_refreshes,
            if self.preview_limits.office {
                "on"
            } else {
                "off"
            },
            preview_bytes,
            self.state.tabs.len(),
            self.state.active_tab,
            self.state.title(),
            self.tasks_overlay.is_open(),
            self.tasks.len(),
            self.tasks.iter().filter(|t| t.running).count(),
            fileinfo,
            fileinfo_rows,
            self.open_dialogs,
            self.config_problems,
            self.info_label.text().to_string(),
            // Context menu: target + offered commands (sections `|`,
            // items `,`) — `<none>` while closed.
            match &self.context_menu {
                Some(handle) => match handle.target {
                    MenuTarget::Item => "item",
                    MenuTarget::Background => "background",
                },
                None => "<none>",
            },
            self.context_menu
                .as_ref()
                .map(|handle| {
                    handle
                        .sections
                        .iter()
                        .map(|section| section.iter().map(|c| c.id()).collect::<Vec<_>>().join(","))
                        .collect::<Vec<_>>()
                        .join("|")
                })
                .unwrap_or_else(|| "<none>".into()),
            help_bindings,
            help_custom,
            help_scroll,
            self.noop_reloads,
            cursor_icon,
            self.path_entry.text().to_string(),
            self.location_active || self.path_entry.is_focus(),
            // Which GDK backend the clipboard was written to — X11 and
            // Wayland keep separate clipboards, so this is the first
            // thing to check when a paste lands in the "wrong" place.
            // GDK's display "name" is "wayland" on Wayland but the X
            // display string (e.g. ":0") on X11 — normalize it.
            {
                let name =
                    gdk::prelude::DisplayExt::name(&gtk::prelude::WidgetExt::display(&self.window))
                        .to_string();
                if name.starts_with(':') {
                    "x11".to_string()
                } else {
                    name
                }
            },
            // Package version, shown right-aligned in the status bar.
            env!("CARGO_PKG_VERSION"),
            // Multi-line clipboard (several marked entries) must not
            // break the single-line report — escape the newlines.
            self.clipboard_text.replace('\n', "\\n"),
        );
    }
}
