#[path = "gui/helper.rs"]
mod helper;

use adw::prelude::*;
use flashbang::devices::{Disk, discover_disks};
use flashbang::flash::Progress;
use flashbang::format::{format_size, format_time};
use flashbang::images::{ImageFile, inspect_image};
use gtk::{Orientation, gio, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

fn main() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id("io.github.furiousbird55.Flashbang")
        .build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Flashbang")
            .default_width(540)
            .build();
        let ui = Ui::build(&window);
        ui.scan();
        window.connect_close_request(move |_| {
            if ui.busy.get() {
                ui.hint
                    .set_label("Keep Flashbang open until the drive is ready.");
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        window.present();
    });
    app.run()
}

struct Ui {
    window: glib::WeakRef<adw::ApplicationWindow>,
    image: RefCell<Option<ImageFile>>,
    disks: RefCell<Vec<Disk>>,
    busy: Cell<bool>,
    scanning: Cell<bool>,
    image_name: gtk::Label,
    choose: gtk::Button,
    drives: gtk::DropDown,
    refresh: gtk::Button,
    verify: gtk::Switch,
    hint: gtk::Label,
    status: gtk::Label,
    progress: gtk::ProgressBar,
    flash: gtk::Button,
}

fn label(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .build()
}

fn row(
    icon: &str,
    title: &str,
    child: &impl IsA<gtk::Widget>,
    action: &impl IsA<gtk::Widget>,
) -> gtk::Box {
    let row = gtk::Box::new(Orientation::Horizontal, 12);
    row.add_css_class("card");
    let column = gtk::Box::new(Orientation::Vertical, 4);
    if gtk::IconTheme::for_display(&row.display()).has_icon(icon) {
        let icon = gtk::Image::from_icon_name(icon);
        icon.set_pixel_size(24);
        icon.set_margin_start(16);
        row.append(&icon);
    } else {
        column.set_margin_start(16);
    }
    column.set_margin_top(14);
    column.set_margin_bottom(14);
    let caption = label(title);
    caption.add_css_class("heading");
    column.append(&caption);
    column.append(child);
    row.append(&column);
    action.set_valign(gtk::Align::Center);
    action.set_margin_end(14);
    row.append(action);
    row
}

impl Ui {
    fn build(window: &adw::ApplicationWindow) -> Rc<Self> {
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new(
            "Flashbang",
            "USB image flasher",
        )));
        let content = gtk::Box::builder()
            .orientation(Orientation::Vertical)
            .spacing(12)
            .margin_start(24)
            .margin_end(24)
            .margin_top(20)
            .margin_bottom(24)
            .build();
        let image_name = label("Drop an image here or choose a file");
        let choose = gtk::Button::with_mnemonic("_Choose…");
        content.append(&row(
            "media-optical-symbolic",
            "Disk image",
            &image_name,
            &choose,
        ));

        let drives = gtk::DropDown::from_strings(&["Scanning…"]);
        drives.set_hexpand(true);
        drives.add_css_class("flat");
        drives.set_tooltip_text(Some("Select the removable drive to overwrite"));
        let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
        refresh.set_tooltip_text(Some("Refresh drives"));
        content.append(&row(
            "drive-removable-media-symbolic",
            "Destination",
            &drives,
            &refresh,
        ));

        let verify = gtk::Switch::new();
        verify.set_tooltip_text(Some("Verify after writing"));
        let detail = label("Read back and compare every image byte");
        detail.add_css_class("dim-label");
        content.append(&row(
            "emblem-ok-symbolic",
            "Verify after writing",
            &detail,
            &verify,
        ));

        let hint = label("");
        hint.set_ellipsize(gtk::pango::EllipsizeMode::None);
        hint.set_wrap(true);
        hint.set_max_width_chars(55);
        hint.set_margin_top(6);
        let progress = gtk::ProgressBar::new();
        let bottom = gtk::Box::new(Orientation::Horizontal, 12);
        let status = label("");
        status.add_css_class("dim-label");
        let flash = gtk::Button::with_mnemonic("_Flash…");
        flash.add_css_class("suggested-action");
        flash.add_css_class("pill");
        flash.set_sensitive(false);
        bottom.append(&status);
        bottom.append(&flash);
        content.append(&hint);
        content.append(&progress);
        content.append(&bottom);

        let shell = gtk::Box::new(Orientation::Vertical, 0);
        shell.append(&header);
        shell.append(&content);
        window.set_content(Some(&shell));
        let ui = Rc::new(Self {
            window: window.downgrade(),
            image: RefCell::default(),
            disks: RefCell::default(),
            busy: Cell::new(false),
            scanning: Cell::new(false),
            image_name,
            choose,
            drives,
            refresh,
            verify,
            hint,
            status,
            progress,
            flash,
        });
        let drop = gtk::DropTarget::new(gio::File::static_type(), gtk::gdk::DragAction::COPY);
        drop.connect_drop(glib::clone!(
            #[weak]
            ui,
            #[upgrade_or]
            false,
            move |_, value, _, _| {
                let Ok(file) = value.get::<gio::File>() else {
                    return false;
                };
                if ui.busy.get() {
                    return false;
                }
                ui.select_image(Some(file));
                true
            }
        ));
        content.add_controller(drop);
        ui.choose.connect_clicked(glib::clone!(
            #[weak]
            ui,
            move |_| ui.pick()
        ));
        ui.refresh.connect_clicked(glib::clone!(
            #[weak]
            ui,
            move |_| ui.scan()
        ));
        ui.drives.connect_selected_notify(glib::clone!(
            #[weak]
            ui,
            move |_| ui.update()
        ));
        ui.flash.connect_clicked(glib::clone!(
            #[weak]
            ui,
            move |_| ui.confirm()
        ));
        ui
    }

    fn selected(&self) -> Option<Disk> {
        let index = (self.drives.selected() as usize).checked_sub(1)?;
        self.disks.borrow().get(index).cloned()
    }

    fn update(&self) {
        let idle = !self.busy.get();
        let ready = idle && !self.scanning.get();
        self.choose.set_sensitive(idle);
        self.verify.set_sensitive(idle);
        self.refresh.set_sensitive(ready);
        self.drives
            .set_sensitive(ready && !self.disks.borrow().is_empty());
        self.flash.set_sensitive(false);
        if !idle {
            return;
        }
        self.progress.set_fraction(0.0);
        self.status.set_label("");
        if self.scanning.get() {
            self.hint.set_label("Scanning removable drives…");
        } else if let Some(disk) = self.selected() {
            let size = self.image.borrow().as_ref().map(|image| image.size_bytes);
            let decision = disk.decision(size);
            self.hint.set_label(decision.label());
            self.status
                .set_label(&format!("{}  ·  {}", disk.path, format_size(disk.size)));
            self.flash.set_sensitive(decision.allowed());
        } else if self.disks.borrow().is_empty() {
            self.hint
                .set_label("Connect a removable drive and refresh.");
        } else {
            self.hint.set_label("Choose the drive to overwrite.");
        }
    }

    fn scan(self: &Rc<Self>) {
        if self.busy.get() || self.scanning.replace(true) {
            return;
        }
        self.update();
        let ui = Rc::clone(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(discover_disks)
                .await
                .unwrap_or_else(|_| Err("Device scan interrupted.".into()));
            let (disks, error) = match result {
                Ok(disks) => (disks.into_iter().filter(|d| d.rm).collect::<Vec<_>>(), None),
                Err(message) => (vec![], Some(message)),
            };
            ui.set_disks(disks);
            ui.scanning.set(false);
            ui.update();
            if let Some(message) = error {
                ui.hint.set_label(&message);
            }
        });
    }

    fn set_disks(&self, disks: Vec<Disk>) {
        // Position zero is always a prompt. Even a single drive needs an
        // explicit choice after each scan.
        let mut labels = vec![if disks.is_empty() {
            "No removable drives".to_owned()
        } else {
            "Select a drive…".to_owned()
        }];
        labels.extend(
            disks
                .iter()
                .map(|d| format!("{} · {} · {}", d.label(), format_size(d.size), d.path)),
        );
        self.disks.replace(disks);
        let names: Vec<_> = labels.iter().map(String::as_str).collect();
        self.drives.set_model(Some(&gtk::StringList::new(&names)));
        self.drives.set_selected(0);
    }

    fn pick(self: &Rc<Self>) {
        let dialog = gtk::FileChooserNative::new(
            Some("Choose a disk image"),
            self.window.upgrade().as_ref(),
            gtk::FileChooserAction::Open,
            Some("Open"),
            Some("Cancel"),
        );
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Disk images"));
        for pattern in ["*.iso", "*.img", "*.raw", "*.ISO", "*.IMG", "*.RAW"] {
            filter.add_pattern(pattern);
        }
        dialog.add_filter(&filter);
        let all = gtk::FileFilter::new();
        all.set_name(Some("All files"));
        all.add_pattern("*");
        dialog.add_filter(&all);
        let ui = self.clone();
        dialog.run_async(move |dialog, response| {
            if response != gtk::ResponseType::Accept || ui.busy.get() {
                return;
            }
            ui.select_image(dialog.file());
        });
    }

    fn select_image(&self, file: Option<gio::File>) {
        let image = file
            .and_then(|f| f.path())
            .ok_or_else(|| "Choose a local file.".to_owned())
            .and_then(inspect_image);
        match image {
            Ok(image) => {
                self.image_name.set_label(&format!(
                    "{} · {}",
                    image.file_name_label(),
                    format_size(image.size_bytes)
                ));
                self.image_name
                    .set_tooltip_text(Some(&image.path.to_string_lossy()));
                self.image.replace(Some(image));
            }
            Err(message) => {
                self.image_name.set_label(&message);
                self.image_name.set_tooltip_text(None);
                self.image.replace(None);
            }
        }
        self.update();
    }

    fn confirm(self: &Rc<Self>) {
        let (Some(image), Some(disk)) = (self.image.borrow().clone(), self.selected()) else {
            return;
        };
        if self.busy.get()
            || self.scanning.get()
            || !disk.decision(Some(image.size_bytes)).allowed()
        {
            return;
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let dialog = gtk::MessageDialog::builder()
            .transient_for(&window)
            .modal(true)
            .destroy_with_parent(true)
            .message_type(gtk::MessageType::Warning)
            .text("Erase this drive?")
            .secondary_text(format!(
                "{}\n{} · {}\n\nAll data on this drive will be lost. Flashbang will write {} ({}).",
                disk.label(),
                disk.path,
                format_size(disk.size),
                image.file_name_label(),
                format_size(image.size_bytes)
            ))
            .build();
        dialog.add_button("Cancel", gtk::ResponseType::Cancel);
        let erase = dialog.add_button("Erase and Flash", gtk::ResponseType::Accept);
        erase.add_css_class("destructive-action");
        dialog.set_default_response(gtk::ResponseType::Cancel);
        let ui = self.clone();
        dialog.run_async(move |dialog, response| {
            dialog.close();
            if response == gtk::ResponseType::Accept && !ui.busy.replace(true) {
                ui.start(image, disk);
            }
        });
    }

    fn start(self: &Rc<Self>, image: ImageFile, disk: Disk) {
        self.update();
        self.progress.set_fraction(0.0);
        self.hint.set_label("Waiting for authentication…");
        self.status.set_label(&disk.path);
        let verify = self.verify.is_active();
        let (tx, rx) = mpsc::channel();
        let ui = self.clone();
        glib::spawn_future_local(async move {
            let task = gio::spawn_blocking(move || {
                helper::run(image, disk, verify, |event| {
                    let _ = tx.send(event);
                })
            });
            let watcher = ui.clone();
            let timer = glib::timeout_add_local(Duration::from_millis(100), move || {
                if let Some(event) = rx.try_iter().last() {
                    watcher.show_progress(event);
                }
                glib::ControlFlow::Continue
            });
            let result = task
                .await
                .unwrap_or_else(|_| Err("Flash worker interrupted.".into()));
            timer.remove();
            ui.busy.set(false);
            ui.update();
            match result {
                Ok(()) => {
                    ui.progress.set_fraction(1.0);
                    ui.hint.set_label(if verify {
                        "Image written and verified."
                    } else {
                        "Image written and synced."
                    });
                }
                Err(error) => {
                    ui.hint.set_label(&error);
                }
            }
        });
    }

    fn show_progress(&self, event: Progress) {
        self.progress.set_fraction(event.percent() as f64 / 100.0);
        self.hint
            .set_label(&format!("{} · {}%", event.stage.label(), event.percent()));
        if event.bytes_per_second > 0 {
            let eta = event
                .total
                .saturating_sub(event.done)
                .div_ceil(event.bytes_per_second);
            self.status.set_label(&format!(
                "{}/s · {} left",
                format_size(event.bytes_per_second),
                format_time(eta)
            ));
        } else {
            self.status.set_label("");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flashbang::flash::Stage;

    #[test]
    #[ignore = "requires a GTK display"]
    fn controls_follow_drive_and_transfer_state() {
        adw::init().unwrap();
        let window = adw::ApplicationWindow::builder().build();
        let ui = Ui::build(&window);
        ui.update();
        assert!(!ui.flash.is_sensitive());
        let mut disk: Disk = serde_json::from_str(
            r#"{"name":"test","path":"/dev/test","maj:min":"0:0","type":"disk",
                "size":4096,"rm":true,"ro":false,"mountpoints":[null]}"#,
        )
        .unwrap();
        disk.sequence = Some(7);
        ui.set_disks(vec![disk.clone()]);
        ui.select_image(Some(gio::File::for_path("Cargo.toml")));
        assert!(ui.selected().is_none());
        assert!(!ui.flash.is_sensitive());
        ui.set_disks(vec![disk.clone(), disk.clone()]);
        assert!(!ui.flash.is_sensitive());
        ui.drives.set_selected(1);
        assert!(ui.flash.is_sensitive());
        ui.confirm();
        let dialog = gtk::Window::list_toplevels()
            .into_iter()
            .find_map(|w| w.downcast::<gtk::MessageDialog>().ok())
            .expect("erase confirmation");
        assert!(dialog.is_modal());
        dialog.response(gtk::ResponseType::Cancel);
        assert!(!ui.busy.get());
        disk.sequence = Some(8);
        ui.set_disks(vec![disk]);
        assert!(!ui.flash.is_sensitive());
        ui.drives.set_selected(1);
        ui.update();
        assert!(ui.flash.is_sensitive());
        ui.disks.borrow_mut()[0].ro = true;
        ui.update();
        assert!(!ui.flash.is_sensitive());
        ui.disks.borrow_mut()[0].ro = false;
        ui.disks.borrow_mut()[0].size = 1;
        ui.update();
        assert!(!ui.flash.is_sensitive());
        ui.disks.borrow_mut()[0].size = 4096;
        ui.busy.set(true);
        ui.update();
        assert!(!ui.flash.is_sensitive());
        assert!(!ui.drives.is_sensitive());
        assert!(!ui.verify.is_sensitive());
        assert!(!ui.choose.is_sensitive());
        assert!(!ui.refresh.is_sensitive());
        ui.show_progress(Progress {
            stage: Stage::Writing,
            done: 1024,
            total: 4096,
            bytes_per_second: 1024,
        });
        assert_eq!(ui.progress.fraction(), 0.25);
        assert!(ui.status.label().contains("3 s left"));
        ui.busy.set(false);
        ui.update();
        assert!(ui.flash.is_sensitive());
    }
}
