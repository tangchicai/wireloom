use std::cell::Cell;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::gio;
use gtk4::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use wireloom_ui_common::open_file_native;

#[derive(Clone, Debug)]
pub struct LightboxItem {
    pub local_path: String,
    pub preview_path: String,
    pub filename: String,
    pub size_label: String,
}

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

/// Displays a confirmation dialog for deleting a non-default channel with a default-checked
/// "merge chat history into default channel" checkbox, danger-red Confirm Delete, and neutral Cancel.
pub fn confirm_delete_channel(
    parent: &adw::ApplicationWindow,
    heading: &str,
    body: &str,
    merge_checkbox_lbl: &str,
    confirm_lbl: &str,
    cancel_lbl: &str,
    on_confirm: impl Fn(bool) + 'static,
) {
    let dlg = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    let chk = gtk4::CheckButton::with_label(merge_checkbox_lbl);
    chk.set_active(true);
    dlg.set_extra_child(Some(&chk));
    dlg.add_response("cancel", cancel_lbl);
    dlg.add_response("confirm", confirm_lbl);
    dlg.set_response_appearance("confirm", adw::ResponseAppearance::Destructive);
    dlg.set_default_response(Some("cancel"));
    dlg.set_close_response("cancel");
    let chk_c = chk.clone();
    dlg.choose(Some(parent), gio::Cancellable::NONE, move |resp| {
        if resp == "confirm" {
            on_confirm(chk_c.is_active());
        }
    });
}

/// Opens an in-app gallery Lightbox viewer for 1..N images with ← / → navigation, Esc close,
/// Save Original, and Open Externally.
pub fn show_image_lightbox(
    parent: &adw::ApplicationWindow,
    items: Vec<LightboxItem>,
    start_idx: usize,
    save_lbl: &str,
    open_ext_lbl: &str,
    close_lbl: &str,
    saved_prefix: &str,
    banner_lbl: gtk4::Label,
) {
    if items.is_empty() {
        return;
    }
    let total = items.len();
    let idx = Rc::new(Cell::new(start_idx.min(total - 1)));
    let items_rc = Rc::new(items);

    let win = gtk4::Window::builder()
        .transient_for(parent)
        .modal(true)
        .default_width(960)
        .default_height(700)
        .decorated(false)
        .build();
    win.add_css_class("wl-lightbox-win");

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    root.set_margin_top(14);
    root.set_margin_bottom(14);
    root.set_margin_start(16);
    root.set_margin_end(16);

    let top_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let counter_lbl = gtk4::Label::new(None);
    counter_lbl.add_css_class("title-4");
    let file_lbl = gtk4::Label::new(None);
    file_lbl.set_hexpand(true);
    file_lbl.set_halign(gtk4::Align::Start);
    file_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    file_lbl.add_css_class("dim-label");

    let save_btn = gtk4::Button::with_label(save_lbl);
    let open_btn = gtk4::Button::with_label(open_ext_lbl);
    let close_btn = gtk4::Button::with_label(close_lbl);
    close_btn.add_css_class("wl-danger-btn");

    top_bar.append(&counter_lbl);
    top_bar.append(&file_lbl);
    top_bar.append(&save_btn);
    top_bar.append(&open_btn);
    top_bar.append(&close_btn);
    root.append(&top_bar);

    let center_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    center_row.set_vexpand(true);
    center_row.set_hexpand(true);

    let prev_btn = gtk4::Button::with_label("‹");
    prev_btn.set_size_request(40, 56);
    prev_btn.set_valign(gtk4::Align::Center);
    prev_btn.set_visible(total > 1);

    let pic = gtk4::Picture::new();
    pic.set_can_shrink(true);
    pic.set_hexpand(true);
    pic.set_vexpand(true);
    pic.set_content_fit(gtk4::ContentFit::Contain);

    let next_btn = gtk4::Button::with_label("›");
    next_btn.set_size_request(40, 56);
    next_btn.set_valign(gtk4::Align::Center);
    next_btn.set_visible(total > 1);

    center_row.append(&prev_btn);
    center_row.append(&pic);
    center_row.append(&next_btn);
    root.append(&center_row);
    win.set_child(Some(&root));

    let refresh_view: Rc<dyn Fn()> = {
        let items_c = items_rc.clone();
        let idx_c = idx.clone();
        let cl = counter_lbl.clone();
        let fl = file_lbl.clone();
        let pic_c = pic.clone();
        Rc::new(move || {
            let i = idx_c.get().min(items_c.len() - 1);
            let it = &items_c[i];
            cl.set_text(&format!("{} / {}", i + 1, items_c.len()));
            fl.set_text(&format!("{} ({})", it.filename, it.size_label));
            let disp_path = if !it.preview_path.is_empty() {
                &it.preview_path
            } else {
                &it.local_path
            };
            match gtk4::gdk_pixbuf::Pixbuf::from_file_at_scale(disp_path, 1920, 1200, true) {
                Ok(pb) => {
                    let fmt = if pb.has_alpha() {
                        gdk::MemoryFormat::R8g8b8a8
                    } else {
                        gdk::MemoryFormat::R8g8b8
                    };
                    let tex = gdk::MemoryTexture::new(
                        pb.width(),
                        pb.height(),
                        fmt,
                        &pb.read_pixel_bytes(),
                        pb.rowstride() as usize,
                    );
                    pic_c.set_paintable(Some(&tex));
                }
                Err(_) => pic_c.set_filename(Some(disp_path)),
            }
        })
    };
    refresh_view();

    {
        let idx_c = idx.clone();
        let rf = refresh_view.clone();
        prev_btn.connect_clicked(move |_| {
            idx_c.set((idx_c.get() + total - 1) % total);
            rf();
        });
    }
    {
        let idx_c = idx.clone();
        let rf = refresh_view.clone();
        next_btn.connect_clicked(move |_| {
            idx_c.set((idx_c.get() + 1) % total);
            rf();
        });
    }
    {
        let items_c = items_rc.clone();
        let idx_c = idx.clone();
        open_btn.connect_clicked(move |_| {
            let it = &items_c[idx_c.get().min(items_c.len() - 1)];
            open_file_native(&it.local_path);
        });
    }
    {
        let items_c = items_rc.clone();
        let idx_c = idx.clone();
        let win_c = win.clone();
        let bl_c = banner_lbl.clone();
        let saved_p = saved_prefix.to_string();
        save_btn.connect_clicked(move |_| {
            let it = items_c[idx_c.get().min(items_c.len() - 1)].clone();
            let fd = gtk4::FileDialog::builder()
                .initial_name(&it.filename)
                .build();
            let bl2 = bl_c.clone();
            let sp = saved_p.clone();
            fd.save(Some(&win_c), gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res
                    && let Some(dest) = file.path()
                    && std::fs::copy(&it.local_path, &dest).is_ok()
                {
                    bl2.set_text(&format!("{sp} {}", dest.display()));
                }
            });
        });
    }
    {
        let w = win.clone();
        close_btn.connect_clicked(move |_| w.close());
    }

    let key_ctl = gtk4::EventControllerKey::new();
    {
        let w = win.clone();
        let idx_c = idx.clone();
        let rf = refresh_view.clone();
        key_ctl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                w.close();
                return gtk4::glib::Propagation::Stop;
            }
            if total > 1 && key == gdk::Key::Left {
                idx_c.set((idx_c.get() + total - 1) % total);
                rf();
                return gtk4::glib::Propagation::Stop;
            }
            if total > 1 && key == gdk::Key::Right {
                idx_c.set((idx_c.get() + 1) % total);
                rf();
                return gtk4::glib::Propagation::Stop;
            }
            gtk4::glib::Propagation::Proceed
        });
    }
    win.add_controller(key_ctl);
    win.present();
}
