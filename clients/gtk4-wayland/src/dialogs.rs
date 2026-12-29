use gtk4::gio;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

/// Displays a native libadwaita destructive confirmation dialog for `danger: true` actions.
pub fn confirm_danger(
    parent: &adw::ApplicationWindow,
    heading: &str,
    body: &str,
    confirm_lbl: &str,
    cancel_lbl: &str,
    on_confirm: impl Fn() + 'static,
) {
    let dlg = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    dlg.add_response("cancel", cancel_lbl);
    dlg.add_response("confirm", confirm_lbl);
    dlg.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
    dlg.set_default_response(Some("cancel"));
    dlg.set_close_response("cancel");
    dlg.choose(Some(parent), gio::Cancellable::NONE, move |resp| {
        if resp == "confirm" {
            on_confirm();
        }
    });
}

/// Displays a native libadwaita single-field input prompt dialog.
pub fn prompt_text(
    parent: &adw::ApplicationWindow,
    heading: &str,
    body: &str,
    placeholder: &str,
    initial: &str,
    confirm_lbl: &str,
    cancel_lbl: &str,
    on_submit: impl Fn(String) + 'static,
) {
    let dlg = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    let entry = gtk4::Entry::builder()
        .placeholder_text(placeholder)
        .text(initial)
        .hexpand(true)
        .activates_default(true)
        .build();
    dlg.set_extra_child(Some(&entry));
    dlg.add_response("cancel", cancel_lbl);
    dlg.add_response("confirm", confirm_lbl);
    dlg.set_response_appearance("confirm", adw::ResponseAppearance::Suggested);
    dlg.set_default_response(Some("confirm"));
    dlg.set_close_response("cancel");
    let e_clone = entry.clone();
    dlg.choose(Some(parent), gio::Cancellable::NONE, move |resp| {
        if resp == "confirm" {
            let txt = e_clone.text().trim().to_string();
            if !txt.is_empty() {
                on_submit(txt);
            }
        }
    });
}

/// Displays a 2-option confirmation dialog for deleting a channel (Keep -> #general vs Delete Messages).
pub fn confirm_delete_channel(
    parent: &adw::ApplicationWindow,
    heading: &str,
    body: &str,
    keep_lbl: &str,
    purge_lbl: &str,
    cancel_lbl: &str,
    on_choice: impl Fn(bool) + 'static,
) {
    let dlg = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    dlg.add_response("cancel", cancel_lbl);
    dlg.add_response("keep", keep_lbl);
    dlg.add_response("purge", purge_lbl);
    dlg.set_response_appearance("purge", adw::ResponseAppearance::Destructive);
    dlg.set_default_response(Some("cancel"));
    dlg.set_close_response("cancel");
    dlg.choose(Some(parent), gio::Cancellable::NONE, move |resp| {
        if resp == "keep" {
            on_choice(true);
        } else if resp == "purge" {
            on_choice(false);
        }
    });
}
