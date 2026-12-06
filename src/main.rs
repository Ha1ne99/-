#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use egui::{
    Align, Align2, Area, Color32, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Frame,
    Id, Key, Layout, Margin, Order, Pos2, Rect, RichText, Rounding, Sense, Stroke, UiBuilder, Vec2,
};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use zip::ZipArchive;

// Палитра: Obsidian Monochrome + чистые акценты
const BG_CANVAS: Color32 = Color32::from_rgb(9, 9, 12);
const BG_HEADER: Color32 = Color32::from_rgb(13, 13, 17);
const BG_CARD: Color32 = Color32::from_rgb(17, 17, 22);
const BG_CARD_HOVER: Color32 = Color32::from_rgb(23, 23, 30);
const BG_SURFACE: Color32 = Color32::from_rgb(27, 27, 35);
const BG_SURFACE_HOVER: Color32 = Color32::from_rgb(36, 36, 46);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(36, 36, 46);
const BORDER_BRIGHT: Color32 = Color32::from_rgb(62, 62, 78);

const TEXT_PRIMARY: Color32 = Color32::from_rgb(248, 249, 252);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(148, 152, 168);
const TEXT_MUTED: Color32 = Color32::from_rgb(104, 108, 124);

const CTA_WHITE: Color32 = Color32::from_rgb(248, 250, 252);
const CTA_WHITE_HOVER: Color32 = Color32::from_rgb(226, 232, 240);
const CTA_TEXT_DARK: Color32 = Color32::from_rgb(9, 9, 12);

const GREEN_OK: Color32 = Color32::from_rgb(16, 185, 129);
const AMBER_BETA: Color32 = Color32::from_rgb(245, 158, 11);
const RED_ERR: Color32 = Color32::from_rgb(239, 68, 68);

const SETTINGS_FILE: &str = "99squad_settings.json";
const LAUNCHER_VERSION: &str = "0.6 BETA";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Settings {
    download_path: String,
    auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            download_path: r"D:\99SQUAD_APPS".to_string(),
            auto_update: true,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum IconKind {
    Clicker,
    Sound,
    Core,
}

#[derive(Debug, Clone)]
struct AppInfo {
    id: &'static str,
    name: &'static str,
    tagline: &'static str,
    version: &'static str,
    description: &'static str,
    category: &'static str,
    rating: f32,
    downloads: &'static str,
    size: &'static str,
    developer: &'static str,
    price: &'static str,
    features: &'static [&'static str],
    requirements: &'static [&'static str],
    file_name: &'static str,
    download_url: &'static str,
    accent: Color32,
    icon: IconKind,
    beta_only: bool,
    installed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Explore,
    Library,
    Settings,
}

#[derive(Debug, Clone)]
struct Toast {
    title: String,
    message: String,
    accent: Color32,
    created_at: f64,
}

#[derive(Default)]
struct DownloadState {
    in_progress: bool,
    app_idx: Option<usize>,
    app_name: String,
    progress: f32,
    status: String,
    finished_event: Option<(String, String, bool)>,
}

enum UiAction {
    Install(usize),
    Run(usize),
    Uninstall(usize),
    OpenDetails(usize),
    BetaNotice(usize),
}

struct StudioLauncher {
    settings: Settings,
    apps: Vec<AppInfo>,
    current_view: View,
    view_anim_start: f64,
    search_query: String,
    selected_category: String,
    details_app_idx: Option<usize>,
    modal_anim_start: f64,
    toast: Option<Toast>,
    download_state: Arc<Mutex<DownloadState>>,
}

impl StudioLauncher {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_fonts(&cc.egui_ctx);
        configure_visuals(&cc.egui_ctx);

        let settings = load_settings();
        let mut app = Self {
            settings,
            apps: build_apps_data(),
            current_view: View::Explore,
            view_anim_start: 0.0,
            search_query: String::new(),
            selected_category: "Все".to_string(),
            details_app_idx: None,
            modal_anim_start: 0.0,
            toast: None,
            download_state: Arc::new(Mutex::new(DownloadState::default())),
        };
        app.refresh_installation_status();
        app
    }

    fn switch_view(&mut self, target: View, now: f64) {
        if self.current_view != target {
            self.current_view = target;
            self.view_anim_start = now;
            if target == View::Explore || target == View::Library {
                self.refresh_installation_status();
            }
        }
    }

    fn show_toast(
        &mut self,
        title: impl Into<String>,
        msg: impl Into<String>,
        accent: Color32,
        now: f64,
    ) {
        self.toast = Some(Toast {
            title: title.into(),
            message: msg.into(),
            accent,
            created_at: now,
        });
    }

    fn save_settings(&self) {
        if let Ok(json) = serde_json::to_string_pretty(&self.settings) {
            let _ = fs::write(SETTINGS_FILE, json);
        }
    }

    fn refresh_installation_status(&mut self) {
        let root = PathBuf::from(&self.settings.download_path);
        for app in &mut self.apps {
            if app.beta_only {
                app.installed = false;
            } else {
                app.installed = find_installed_exe(&root, app.id, app.file_name).is_some();
            }
        }
    }

    fn start_install(&mut self, idx: usize, ctx: &egui::Context, now: f64) {
        if self.apps[idx].beta_only {
            let name = self.apps[idx].name;
            self.show_toast(
                "Бета-версия",
                format!("{} пока недоступен для скачивания", name),
                AMBER_BETA,
                now,
            );
            return;
        }

        let busy_app = {
            let state = self.download_state.lock().unwrap();
            if state.in_progress {
                Some(state.app_name.clone())
            } else {
                None
            }
        };

        if let Some(name) = busy_app {
            self.show_toast(
                "Загрузка уже идёт",
                format!("Дождитесь завершения «{}»", name),
                AMBER_BETA,
                now,
            );
            return;
        }

        let app_id = self.apps[idx].id.to_string();
        let app_name = self.apps[idx].name.to_string();
        let file_name = self.apps[idx].file_name.to_string();
        let url = self.apps[idx].download_url.trim().to_string();
        let download_dir = PathBuf::from(&self.settings.download_path);

        if url.is_empty() || (!url.starts_with("https://") && !url.starts_with("http://")) {
            self.show_toast(
                "Нет прямой ссылки",
                format!("Укажите URL в download_url для «{}»", app_name),
                RED_ERR,
                now,
            );
            return;
        }

        if let Err(err) = fs::create_dir_all(&download_dir) {
            self.show_toast(
                "Ошибка папки",
                format!("Не удалось создать папку: {}", err),
                RED_ERR,
                now,
            );
            return;
        }

        {
            let mut state = self.download_state.lock().unwrap();
            state.in_progress = true;
            state.app_idx = Some(idx);
            state.app_name = app_name.clone();
            state.progress = 0.0;
            state.status = "Подключение...".to_string();
            state.finished_event = None;
        }

        let shared_state = Arc::clone(&self.download_state);
        let repaint_ctx = ctx.clone();

        thread::spawn(move || {
            let result = download_and_install(
                &url,
                &download_dir,
                &app_id,
                &file_name,
                &shared_state,
                &repaint_ctx,
            );

            let mut state = shared_state.lock().unwrap();
            state.in_progress = false;
            state.app_idx = None;
            match result {
                Ok(was_archive) => {
                    state.progress = 1.0;
                    state.status = "Готово".to_string();
                    let msg = if was_archive {
                        format!("{} скачан и распакован", app_name)
                    } else {
                        format!("{} готов к запуску", app_name)
                    };
                    state.finished_event = Some(("Установка завершена".to_string(), msg, false));
                }
                Err(err) => {
                    state.progress = 0.0;
                    state.status = "Ошибка".to_string();
                    state.finished_event = Some((
                        "Ошибка установки".to_string(),
                        format!("{}: {}", app_name, err),
                        true,
                    ));
                }
            }
            repaint_ctx.request_repaint();
        });
    }

    fn run_app(&mut self, idx: usize, now: f64) {
        let app_id = self.apps[idx].id;
        let app_name = self.apps[idx].name;
        let file_name = self.apps[idx].file_name;
        let accent = self.apps[idx].accent;
        let root = PathBuf::from(&self.settings.download_path);

        let Some(exe_path) = find_installed_exe(&root, app_id, file_name) else {
            self.refresh_installation_status();
            self.show_toast(
                "Файл не найден",
                format!("Исполняемый файл {} отсутствует на диске", file_name),
                RED_ERR,
                now,
            );
            return;
        };

        let work_dir = exe_path.parent().unwrap_or(&root);
        match Command::new(&exe_path).current_dir(work_dir).spawn() {
            Ok(_) => {
                self.show_toast("Запущено", format!("Открывается {}", app_name), accent, now);
            }
            Err(err) => {
                self.show_toast("Ошибка запуска", err.to_string(), RED_ERR, now);
            }
        }
    }

    fn uninstall_app(&mut self, idx: usize, now: f64) {
        let app_id = self.apps[idx].id;
        let app_name = self.apps[idx].name;
        let file_name = self.apps[idx].file_name;
        let root = PathBuf::from(&self.settings.download_path);

        let app_dir = root.join(app_id);
        let direct_file = root.join(file_name);
        let mut removed_anything = false;
        let mut last_err: Option<String> = None;

        if app_dir.exists() {
            match fs::remove_dir_all(&app_dir) {
                Ok(_) => removed_anything = true,
                Err(e) => last_err = Some(e.to_string()),
            }
        }

        if direct_file.exists() {
            match fs::remove_file(&direct_file) {
                Ok(_) => removed_anything = true,
                Err(e) => last_err = Some(e.to_string()),
            }
        }

        if let Some(err) = last_err {
            self.refresh_installation_status();
            self.show_toast("Ошибка удаления", err, RED_ERR, now);
            return;
        }

        self.refresh_installation_status();
        if removed_anything {
            self.show_toast(
                "Удалено",
                format!("{} удалён с диска", app_name),
                TEXT_SECONDARY,
                now,
            );
        } else {
            self.show_toast("Уже удалено", "Файлы приложения не найдены", TEXT_SECONDARY, now);
        }
    }

    fn handle_action(&mut self, action: UiAction, ctx: &egui::Context, now: f64) {
        match action {
            UiAction::Install(idx) => self.start_install(idx, ctx, now),
            UiAction::Run(idx) => self.run_app(idx, now),
            UiAction::Uninstall(idx) => self.uninstall_app(idx, now),
            UiAction::OpenDetails(idx) => {
                self.details_app_idx = Some(idx);
                self.modal_anim_start = now;
            }
            UiAction::BetaNotice(idx) => {
                let name = self.apps[idx].name;
                self.show_toast(
                    "Бета-версия",
                    format!("{} находится в закрытом тестировании", name),
                    AMBER_BETA,
                    now,
                );
            }
        }
    }

    fn sync_download_events(&mut self, now: f64) {
        let finished = {
            let mut state = self.download_state.lock().unwrap();
            state.finished_event.take()
        };

        if let Some((title, msg, is_error)) = finished {
            let accent = if is_error { RED_ERR } else { GREEN_OK };
            self.show_toast(title, msg, accent, now);
            self.refresh_installation_status();
        }
    }

    fn render_top_nav(&mut self, ctx: &egui::Context, now: f64) {
        let installed_count = self.apps.iter().filter(|a| a.installed).count();

        egui::TopBottomPanel::top("top_nav")
            .exact_height(70.0)
            .frame(
                Frame::none()
                    .fill(BG_HEADER)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(28.0, 12.0)),
            )
            .show(ctx, |ui| {
                let rect = ui.max_rect();

                // Левый блок: логотип 99SQ + название
                ui.allocate_new_ui(UiBuilder::new().max_rect(rect), |ui| {
                    ui.horizontal_centered(|ui| {
                        let (logo_rect, _) =
                            ui.allocate_exact_size(Vec2::new(36.0, 36.0), Sense::hover());
                        ui.painter()
                            .rect_filled(logo_rect, Rounding::same(9.0), Color32::BLACK);
                        ui.painter().rect_stroke(
                            logo_rect,
                            Rounding::same(9.0),
                            Stroke::new(1.0_f32, BORDER_BRIGHT),
                        );
                        ui.painter().text(
                            Pos2::new(logo_rect.center().x, logo_rect.center().y - 6.0),
                            Align2::CENTER_CENTER,
                            "99",
                            FontId::proportional(11.0),
                            TEXT_PRIMARY,
                        );
                        ui.painter().text(
                            Pos2::new(logo_rect.center().x, logo_rect.center().y + 6.0),
                            Align2::CENTER_CENTER,
                            "SQ",
                            FontId::proportional(11.0),
                            TEXT_SECONDARY,
                        );

                        ui.add_space(10.0);
                        ui.vertical(|ui| {
                            ui.add_space(5.0);
                            ui.label(
                                RichText::new("99SQUAD STUDIO")
                                    .size(14.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new(format!("LAUNCHER {}", LAUNCHER_VERSION))
                                    .size(10.0)
                                    .color(TEXT_MUTED),
                            );
                        });
                    });
                });

                // Центр: сегментированная капсула навигации
                let nav_rect = Rect::from_center_size(rect.center(), Vec2::new(368.0, 40.0));
                ui.allocate_new_ui(UiBuilder::new().max_rect(nav_rect), |ui| {
                    Frame::none()
                        .fill(BG_CARD)
                        .rounding(Rounding::same(99.0))
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .inner_margin(Margin::same(4.0))
                        .show(ui, |ui| {
                            let inner = ui.max_rect();
                            let tab_w = inner.width() / 3.0;
                            let target_idx = match self.current_view {
                                View::Explore => 0.0,
                                View::Library => 1.0,
                                View::Settings => 2.0,
                            };
                            let slide = ctx.animate_value_with_time(
                                Id::new("top_nav_slide"),
                                target_idx,
                                0.18,
                            );

                            let pill_rect = Rect::from_min_size(
                                Pos2::new(inner.left() + slide * tab_w, inner.top()),
                                Vec2::new(tab_w, inner.height()),
                            );
                            ui.painter()
                                .rect_filled(pill_rect, Rounding::same(99.0), BG_SURFACE_HOVER);
                            ui.painter().rect_stroke(
                                pill_rect,
                                Rounding::same(99.0),
                                Stroke::new(1.0_f32, BORDER_BRIGHT),
                            );

                            let lib_label = if installed_count > 0 {
                                format!("Библиотека ({})", installed_count)
                            } else {
                                "Библиотека".to_string()
                            };

                            let tabs = [
                                ("Каталог".to_string(), View::Explore),
                                (lib_label, View::Library),
                                ("Настройки".to_string(), View::Settings),
                            ];

                            for (i, (label, view)) in tabs.into_iter().enumerate() {
                                let cell = Rect::from_min_size(
                                    Pos2::new(inner.left() + i as f32 * tab_w, inner.top()),
                                    Vec2::new(tab_w, inner.height()),
                                );
                                let resp =
                                    ui.interact(cell, Id::new(("nav_tab", i)), Sense::click());
                                if resp.hovered() {
                                    ctx.set_cursor_icon(CursorIcon::PointingHand);
                                }
                                let active = self.current_view == view;
                                let color = if active {
                                    TEXT_PRIMARY
                                } else if resp.hovered() {
                                    Color32::from_rgb(205, 208, 220)
                                } else {
                                    TEXT_SECONDARY
                                };

                                ui.painter().text(
                                    cell.center(),
                                    Align2::CENTER_CENTER,
                                    label,
                                    FontId::proportional(13.0),
                                    color,
                                );

                                if resp.clicked() {
                                    self.switch_view(view, now);
                                }
                            }
                        });
                });

                // Правый блок: соцсети
                ui.allocate_new_ui(UiBuilder::new().max_rect(rect), |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if pill_ghost_button(ui, "YouTube", Vec2::new(84.0, 32.0)).clicked() {
                            let _ = open::that("https://www.youtube.com/@Ha1ne99");
                        }
                        ui.add_space(6.0);
                        if pill_ghost_button(ui, "Telegram", Vec2::new(88.0, 32.0)).clicked() {
                            let _ = open::that("https://t.me/deveddevedsquad");
                        }
                    });
                });
            });
    }

    fn render_explore(&mut self, ui: &mut egui::Ui, anim_t: f32) -> Option<UiAction> {
        let mut action = None;
        let dl_snapshot = {
            let s = self.download_state.lock().unwrap();
            (s.in_progress, s.app_idx, s.progress, s.status.clone())
        };

        let hero_idx = self
            .apps
            .iter()
            .position(|a| a.id == "dexter_assistant");

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space((1.0 - anim_t) * 14.0);

                let max_w = ui.available_width().min(1220.0);
                let side_pad = ((ui.available_width() - max_w) * 0.5).max(0.0);

                Frame::none()
                    .inner_margin(Margin::symmetric(side_pad, 0.0))
                    .show(ui, |ui| {
                        if self.search_query.trim().is_empty() && self.selected_category == "Все" {
                            if let Some(h_idx) = hero_idx {
                                if let Some(a) =
                                    render_hero_banner(ui, h_idx, &self.apps[h_idx], &dl_snapshot)
                                {
                                    action = Some(a);
                                }
                                ui.add_space(22.0);
                            }
                        }

                        // Панель фильтров и поиска
                        ui.horizontal(|ui| {
                            let categories = [
                                "Все",
                                "Голосовые помощники",
                                "Автоматизация",
                                "Аудио",
                            ];

                            for cat in categories {
                                let active = self.selected_category == cat;
                                if category_chip(ui, cat, active).clicked() {
                                    self.selected_category = cat.to_string();
                                }
                                ui.add_space(4.0);
                            }

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                Frame::none()
                                    .fill(BG_CARD)
                                    .rounding(Rounding::same(99.0))
                                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                    .inner_margin(Margin::symmetric(14.0, 7.0))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(&mut self.search_query)
                                                    .hint_text("Поиск по каталогу...")
                                                    .desired_width(220.0)
                                                    .frame(false),
                                            );
                                            if !self.search_query.is_empty()
                                                && ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new("✕")
                                                                .size(11.0)
                                                                .color(TEXT_SECONDARY),
                                                        )
                                                        .fill(Color32::TRANSPARENT),
                                                    )
                                                    .clicked()
                                            {
                                                self.search_query.clear();
                                            }
                                        });
                                    });
                            });
                        });

                        ui.add_space(18.0);

                        let query = self.search_query.trim().to_lowercase();
                        let filtered: Vec<usize> = self
                            .apps
                            .iter()
                            .enumerate()
                            .filter(|(_, app)| {
                                let cat_ok = self.selected_category == "Все"
                                    || app.category == self.selected_category;
                                let search_ok = query.is_empty()
                                    || app.name.to_lowercase().contains(&query)
                                    || app.tagline.to_lowercase().contains(&query)
                                    || app.description.to_lowercase().contains(&query)
                                    || app.category.to_lowercase().contains(&query);
                                cat_ok && search_ok
                            })
                            .map(|(i, _)| i)
                            .collect();

                        if filtered.is_empty() {
                            ui.add_space(64.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("Ничего не найдено")
                                        .size(18.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new("Попробуйте другой запрос или сбросьте фильтры")
                                        .size(13.0)
                                        .color(TEXT_SECONDARY),
                                );
                            });
                        } else {
                            for pair in filtered.chunks(2) {
                                ui.columns(2, |cols| {
                                    if let Some(&idx0) = pair.first() {
                                        Frame::none()
                                            .inner_margin(Margin {
                                                left: 0.0,
                                                right: 7.0,
                                                top: 0.0,
                                                bottom: 0.0,
                                            })
                                            .show(&mut cols[0], |ui| {
                                                if let Some(a) = render_bento_card(
                                                    ui,
                                                    idx0,
                                                    &self.apps[idx0],
                                                    &dl_snapshot,
                                                ) {
                                                    action = Some(a);
                                                }
                                            });
                                    }
                                    if let Some(&idx1) = pair.get(1) {
                                        Frame::none()
                                            .inner_margin(Margin {
                                                left: 7.0,
                                                right: 0.0,
                                                top: 0.0,
                                                bottom: 0.0,
                                            })
                                            .show(&mut cols[1], |ui| {
                                                if let Some(a) = render_bento_card(
                                                    ui,
                                                    idx1,
                                                    &self.apps[idx1],
                                                    &dl_snapshot,
                                                ) {
                                                    action = Some(a);
                                                }
                                            });
                                    }
                                });
                                ui.add_space(14.0);
                            }
                        }

                        ui.add_space(36.0);
                    });
            });

        action
    }

    fn render_library(&mut self, ui: &mut egui::Ui, anim_t: f32, now: f64) -> Option<UiAction> {
        let mut action = None;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space((1.0 - anim_t) * 14.0);

                let max_w = ui.available_width().min(960.0);
                let side_pad = ((ui.available_width() - max_w) * 0.5).max(0.0);

                Frame::none()
                    .inner_margin(Margin::symmetric(side_pad, 0.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("Библиотека")
                                        .size(26.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.add_space(2.0);
                                ui.label(
                                    RichText::new(format!(
                                        "Папка установки: {}",
                                        self.settings.download_path
                                    ))
                                    .size(13.0)
                                    .color(TEXT_SECONDARY),
                                );
                            });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if secondary_pill(ui, "Открыть папку", Vec2::new(136.0, 34.0))
                                    .clicked()
                                {
                                    let _ = fs::create_dir_all(&self.settings.download_path);
                                    let _ = open::that(&self.settings.download_path);
                                }
                            });
                        });

                        ui.add_space(22.0);

                        let installed: Vec<usize> = self
                            .apps
                            .iter()
                            .enumerate()
                            .filter(|(_, a)| a.installed)
                            .map(|(i, _)| i)
                            .collect();

                        if installed.is_empty() {
                            Frame::none()
                                .fill(BG_CARD)
                                .rounding(Rounding::same(18.0))
                                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .inner_margin(Margin::symmetric(24.0, 52.0))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new("Библиотека пока пуста")
                                                .size(18.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(6.0);
                                        ui.label(
                                            RichText::new(
                                                "Установленные программы появятся здесь для быстрого запуска",
                                            )
                                            .size(13.5)
                                            .color(TEXT_SECONDARY),
                                        );
                                        ui.add_space(18.0);
                                        if primary_pill(
                                            ui,
                                            "Перейти в каталог",
                                            Vec2::new(168.0, 36.0),
                                        )
                                        .clicked()
                                        {
                                            self.switch_view(View::Explore, now);
                                        }
                                    });
                                });
                            return;
                        }

                        for idx in installed {
                            let app = &self.apps[idx];
                            Frame::none()
                                .fill(BG_CARD)
                                .rounding(Rounding::same(16.0))
                                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .inner_margin(Margin::same(16.0))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        paint_app_icon(ui, app.icon, app.accent, 46.0);
                                        ui.add_space(12.0);

                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(app.name)
                                                        .size(16.0)
                                                        .strong()
                                                        .color(TEXT_PRIMARY),
                                                );
                                                ui.add_space(6.0);
                                                tag_badge(
                                                    ui,
                                                    &format!("v{}", app.version),
                                                    app.accent,
                                                );
                                            });
                                            ui.add_space(3.0);
                                            ui.label(
                                                RichText::new(format!(
                                                    "{}  •  {}  •  {}",
                                                    app.category, app.size, app.file_name
                                                ))
                                                .size(12.5)
                                                .color(TEXT_SECONDARY),
                                            );
                                        });

                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if danger_pill(ui, "Удалить", Vec2::new(88.0, 34.0))
                                                    .clicked()
                                                {
                                                    action = Some(UiAction::Uninstall(idx));
                                                }
                                                ui.add_space(8.0);
                                                if secondary_pill(
                                                    ui,
                                                    "Подробнее",
                                                    Vec2::new(104.0, 34.0),
                                                )
                                                .clicked()
                                                {
                                                    action = Some(UiAction::OpenDetails(idx));
                                                }
                                                ui.add_space(8.0);
                                                if primary_pill(
                                                    ui,
                                                    "Запустить",
                                                    Vec2::new(112.0, 34.0),
                                                )
                                                .clicked()
                                                {
                                                    action = Some(UiAction::Run(idx));
                                                }
                                            },
                                        );
                                    });
                                });
                            ui.add_space(10.0);
                        }
                    });
            });

        action
    }

    fn render_settings(&mut self, ui: &mut egui::Ui, anim_t: f32, now: f64) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space((1.0 - anim_t) * 14.0);

                let max_w = ui.available_width().min(760.0);
                let side_pad = ((ui.available_width() - max_w) * 0.5).max(0.0);

                Frame::none()
                    .inner_margin(Margin::symmetric(side_pad, 0.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Настройки")
                                .size(26.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new("Параметры установки и поведения лаунчера")
                                .size(13.5)
                                .color(TEXT_SECONDARY),
                        );

                        ui.add_space(22.0);

                        Frame::none()
                            .fill(BG_CARD)
                            .rounding(Rounding::same(18.0))
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .inner_margin(Margin::same(22.0))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.label(
                                    RichText::new("ПАПКА УСТАНОВКИ")
                                        .size(11.0)
                                        .strong()
                                        .color(TEXT_MUTED),
                                );
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(
                                        "Сюда сохраняются .exe файлы и распакованные ZIP-архивы из каталога",
                                    )
                                    .size(13.0)
                                    .color(TEXT_SECONDARY),
                                );
                                ui.add_space(12.0);

                                ui.horizontal(|ui| {
                                    Frame::none()
                                        .fill(BG_SURFACE)
                                        .rounding(Rounding::same(10.0))
                                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                        .inner_margin(Margin::symmetric(12.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut self.settings.download_path,
                                                )
                                                .desired_width(ui.available_width() - 196.0)
                                                .frame(false),
                                            );
                                        });
                                    ui.add_space(8.0);
                                    if secondary_pill(ui, "Обзор", Vec2::new(82.0, 34.0)).clicked()
                                    {
                                        let mut dialog = rfd::FileDialog::new();
                                        if Path::new(&self.settings.download_path).exists() {
                                            dialog =
                                                dialog.set_directory(&self.settings.download_path);
                                        }
                                        if let Some(folder) = dialog.pick_folder() {
                                            self.settings.download_path =
                                                folder.to_string_lossy().to_string();
                                            self.save_settings();
                                            self.refresh_installation_status();
                                            self.show_toast(
                                                "Папка обновлена",
                                                self.settings.download_path.clone(),
                                                GREEN_OK,
                                                now,
                                            );
                                        }
                                    }
                                    ui.add_space(6.0);
                                    if secondary_pill(ui, "Открыть", Vec2::new(86.0, 34.0))
                                        .clicked()
                                    {
                                        let _ = fs::create_dir_all(&self.settings.download_path);
                                        let _ = open::that(&self.settings.download_path);
                                    }
                                });
                            });

                        ui.add_space(14.0);

                        Frame::none()
                            .fill(BG_CARD)
                            .rounding(Rounding::same(18.0))
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .inner_margin(Margin::same(22.0))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new("Автоматическая проверка обновлений")
                                                .size(14.5)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.add_space(2.0);
                                        ui.label(
                                            RichText::new(
                                                "Проверять наличие свежих сборок при запуске лаунчера",
                                            )
                                            .size(12.5)
                                            .color(TEXT_SECONDARY),
                                        );
                                    });

                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if toggle_switch(ui, &mut self.settings.auto_update)
                                            .changed()
                                        {
                                            self.save_settings();
                                        }
                                    });
                                });

                                ui.add_space(18.0);
                                ui.separator();
                                ui.add_space(16.0);

                                ui.horizontal(|ui| {
                                    if primary_pill(
                                        ui,
                                        "Сохранить изменения",
                                        Vec2::new(186.0, 36.0),
                                    )
                                    .clicked()
                                    {
                                        self.save_settings();
                                        self.refresh_installation_status();
                                        self.show_toast(
                                            "Сохранено",
                                            "Настройки записаны в 99squad_settings.json",
                                            GREEN_OK,
                                            now,
                                        );
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "99SQUAD STUDIO  •  v{}",
                                                LAUNCHER_VERSION
                                            ))
                                            .size(12.0)
                                            .color(TEXT_MUTED),
                                        );
                                    });
                                });
                            });
                    });
            });
    }

    fn render_details_modal(&mut self, ctx: &egui::Context, now: f64) -> Option<UiAction> {
        let Some(idx) = self.details_app_idx else {
            return None;
        };

        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.details_app_idx = None;
            return None;
        }

        let t = ((now - self.modal_anim_start) / 0.18).clamp(0.0, 1.0) as f32;
        let eased = 1.0 - (1.0 - t).powi(3);
        if t < 1.0 {
            ctx.request_repaint();
        }

        let mut action = None;
        let mut close_requested = false;
        let app = &self.apps[idx];
        let screen = ctx.screen_rect();

        Area::new(Id::new("modal_backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let resp = ui.allocate_rect(screen, Sense::click());
                ui.painter().rect_filled(
                    screen,
                    Rounding::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, (175.0 * eased) as u8),
                );
                if resp.clicked() {
                    close_requested = true;
                }
            });

        let modal_w = (screen.width() - 80.0).clamp(520.0, 760.0);
        let modal_h = (screen.height() - 90.0).clamp(440.0, 620.0);
        let y_offset = (1.0 - eased) * 18.0;

        Area::new(Id::new("modal_sheet"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::new(0.0, y_offset))
            .show(ctx, |ui| {
                Frame::none()
                    .fill(BG_CARD)
                    .rounding(Rounding::same(22.0))
                    .stroke(Stroke::new(1.0_f32, BORDER_BRIGHT))
                    .inner_margin(Margin::same(24.0))
                    .show(ui, |ui| {
                        ui.set_width(modal_w);
                        ui.set_height(modal_h);

                        ui.horizontal(|ui| {
                            paint_app_icon(ui, app.icon, app.accent, 52.0);
                            ui.add_space(14.0);
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(app.name)
                                            .size(21.0)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    ui.add_space(8.0);
                                    if app.beta_only {
                                        tag_badge(ui, "БЕТА-ВЕРСИЯ", AMBER_BETA);
                                    } else {
                                        tag_badge(ui, &format!("v{}", app.version), app.accent);
                                    }
                                });
                                ui.add_space(3.0);
                                let meta = if app.beta_only {
                                    format!(
                                        "{}  •  {}  •  {}",
                                        app.category, app.version, app.price
                                    )
                                } else {
                                    format!(
                                        "{}  •  ★ {:.1}  •  {} загрузок  •  {}  •  {}",
                                        app.category,
                                        app.rating,
                                        app.downloads,
                                        app.size,
                                        app.price
                                    )
                                };
                                ui.label(RichText::new(meta).size(12.5).color(TEXT_SECONDARY));
                            });

                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                let close_btn = egui::Button::new(
                                    RichText::new("✕").size(14.0).color(TEXT_SECONDARY),
                                )
                                .fill(BG_SURFACE)
                                .rounding(Rounding::same(99.0))
                                .min_size(Vec2::new(32.0, 32.0));
                                let r = ui.add(close_btn);
                                if r.hovered() {
                                    ctx.set_cursor_icon(CursorIcon::PointingHand);
                                }
                                if r.clicked() {
                                    close_requested = true;
                                }
                            });
                        });

                        ui.add_space(16.0);
                        ui.separator();
                        ui.add_space(14.0);

                        egui::ScrollArea::vertical()
                            .max_height(modal_h - 152.0)
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("О ПРИЛОЖЕНИИ")
                                        .size(11.0)
                                        .strong()
                                        .color(TEXT_MUTED),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(app.description)
                                        .size(13.5)
                                        .color(TEXT_PRIMARY),
                                );

                                ui.add_space(18.0);
                                ui.columns(2, |cols| {
                                    cols[0].label(
                                        RichText::new("ВОЗМОЖНОСТИ")
                                            .size(11.0)
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    cols[0].add_space(8.0);
                                    for feat in app.features {
                                        cols[0].horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new("•").strong().color(app.accent),
                                            );
                                            ui.label(
                                                RichText::new(*feat)
                                                    .size(12.5)
                                                    .color(TEXT_SECONDARY),
                                            );
                                        });
                                        cols[0].add_space(3.0);
                                    }

                                    cols[1].label(
                                        RichText::new("СИСТЕМНЫЕ ТРЕБОВАНИЯ")
                                            .size(11.0)
                                            .strong()
                                            .color(TEXT_MUTED),
                                    );
                                    cols[1].add_space(8.0);
                                    Frame::none()
                                        .fill(BG_SURFACE)
                                        .rounding(Rounding::same(14.0))
                                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                        .inner_margin(Margin::same(14.0))
                                        .show(&mut cols[1], |ui| {
                                            ui.set_min_width(ui.available_width());
                                            for req in app.requirements {
                                                ui.label(
                                                    RichText::new(format!("•  {}", req))
                                                        .size(12.5)
                                                        .color(TEXT_PRIMARY),
                                                );
                                                ui.add_space(4.0);
                                            }
                                            ui.add_space(8.0);
                                            ui.label(
                                                RichText::new(format!(
                                                    "Разработчик: {}",
                                                    app.developer
                                                ))
                                                .size(11.5)
                                                .color(TEXT_MUTED),
                                            );
                                        });
                                });
                            });

                        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                            ui.horizontal(|ui| {
                                if app.beta_only {
                                    if beta_pill(ui, "Бета-версия", Vec2::new(146.0, 38.0))
                                        .clicked()
                                    {
                                        action = Some(UiAction::BetaNotice(idx));
                                    }
                                } else if app.installed {
                                    if primary_pill(ui, "Запустить", Vec2::new(132.0, 38.0))
                                        .clicked()
                                    {
                                        action = Some(UiAction::Run(idx));
                                        close_requested = true;
                                    }
                                    ui.add_space(8.0);
                                    if danger_pill(ui, "Удалить", Vec2::new(104.0, 38.0)).clicked()
                                    {
                                        action = Some(UiAction::Uninstall(idx));
                                        close_requested = true;
                                    }
                                } else if primary_pill(ui, "Установить", Vec2::new(140.0, 38.0))
                                    .clicked()
                                {
                                    action = Some(UiAction::Install(idx));
                                    close_requested = true;
                                }

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if !app.beta_only
                                        && !app.download_url.is_empty()
                                        && secondary_pill(
                                            ui,
                                            "Прямая ссылка",
                                            Vec2::new(132.0, 38.0),
                                        )
                                        .clicked()
                                    {
                                        let _ = open::that(app.download_url);
                                    }
                                });
                            });
                            ui.add_space(12.0);
                            ui.separator();
                        });
                    });
            });

        if close_requested {
            self.details_app_idx = None;
        }

        action
    }

    fn render_floating_hud(&mut self, ctx: &egui::Context, now: f64) {
        let (in_progress, app_name, progress, status) = {
            let s = self.download_state.lock().unwrap();
            (s.in_progress, s.app_name.clone(), s.progress, s.status.clone())
        };

        if in_progress {
            let stage = if status.starts_with("Распаковка") {
                "Распаковка"
            } else {
                "Загрузка"
            };

            Area::new(Id::new("download_hud"))
                .order(Order::Foreground)
                .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -20.0))
                .show(ctx, |ui| {
                    Frame::none()
                        .fill(Color32::from_rgba_unmultiplied(18, 18, 24, 245))
                        .rounding(Rounding::same(16.0))
                        .stroke(Stroke::new(1.0_f32, BORDER_BRIGHT))
                        .inner_margin(Margin::symmetric(18.0, 12.0))
                        .show(ui, |ui| {
                            ui.set_width(360.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("{}: {}", stage, app_name))
                                        .size(13.0)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(status).size(12.0).color(TEXT_SECONDARY),
                                    );
                                });
                            });
                            ui.add_space(8.0);
                            paint_progress_bar(ui, progress, GREEN_OK, 6.0);
                        });
                });
        }

        if let Some(toast) = self.toast.clone() {
            let elapsed = now - toast.created_at;
            if elapsed > 4.2 {
                self.toast = None;
            } else {
                let enter = (elapsed / 0.2).clamp(0.0, 1.0) as f32;
                let slide_y = (1.0 - (1.0 - (1.0 - enter).powi(3))) * 16.0;
                ctx.request_repaint_after(Duration::from_millis(32));

                Area::new(Id::new("toast_area"))
                    .order(Order::Tooltip)
                    .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-22.0, -20.0 + slide_y))
                    .show(ctx, |ui| {
                        let resp = Frame::none()
                            .fill(Color32::from_rgba_unmultiplied(20, 20, 27, 248))
                            .rounding(Rounding::same(14.0))
                            .stroke(Stroke::new(1.0_f32, BORDER_BRIGHT))
                            .inner_margin(Margin::symmetric(16.0, 12.0))
                            .show(ui, |ui| {
                                ui.set_min_width(240.0);
                                ui.set_max_width(340.0);
                                ui.horizontal(|ui| {
                                    let (bar, _) = ui.allocate_exact_size(
                                        Vec2::new(3.5, 32.0),
                                        Sense::hover(),
                                    );
                                    ui.painter().rect_filled(
                                        bar,
                                        Rounding::same(2.0),
                                        toast.accent,
                                    );
                                    ui.add_space(10.0);
                                    ui.vertical(|ui| {
                                        ui.label(
                                            RichText::new(&toast.title)
                                                .size(13.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.label(
                                            RichText::new(&toast.message)
                                                .size(12.0)
                                                .color(TEXT_SECONDARY),
                                        );
                                    });
                                });
                            });

                        if ui
                            .interact(resp.response.rect, Id::new("toast_dismiss"), Sense::click())
                            .clicked()
                        {
                            self.toast = None;
                        }
                    });
            }
        }
    }
}

impl eframe::App for StudioLauncher {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = ctx.input(|i| i.time);
        if self.view_anim_start == 0.0 {
            self.view_anim_start = now;
        }
        let raw_t = ((now - self.view_anim_start) / 0.22).clamp(0.0, 1.0) as f32;
        let eased_t = 1.0 - (1.0 - raw_t).powi(3);
        if raw_t < 1.0 {
            ctx.request_repaint();
        }

        self.sync_download_events(now);
        self.render_top_nav(ctx, now);

        let mut pending_action = None;

        egui::CentralPanel::default()
            .frame(
                Frame::none()
                    .fill(BG_CANVAS)
                    .inner_margin(Margin::symmetric(28.0, 22.0)),
            )
            .show(ctx, |ui| match self.current_view {
                View::Explore => pending_action = self.render_explore(ui, eased_t),
                View::Library => pending_action = self.render_library(ui, eased_t, now),
                View::Settings => self.render_settings(ui, eased_t, now),
            });

        if let Some(modal_action) = self.render_details_modal(ctx, now) {
            pending_action = Some(modal_action);
        }

        if let Some(action) = pending_action {
            self.handle_action(action, ctx, now);
        }

        self.render_floating_hud(ctx, now);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_settings();
    }
}

fn render_hero_banner(
    ui: &mut egui::Ui,
    idx: usize,
    app: &AppInfo,
    dl: &(bool, Option<usize>, f32, String),
) -> Option<UiAction> {
    let mut action = None;
    let is_downloading_this = dl.0 && dl.1 == Some(idx);

    let frame = Frame::none()
        .fill(BG_CARD)
        .rounding(Rounding::same(22.0))
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .inner_margin(Margin::same(26.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());

            let rect = ui.max_rect();
            let glow_center = Pos2::new(rect.right() - 120.0, rect.center().y);
            for i in 0..4 {
                let r = 170.0 - i as f32 * 30.0;
                let a = 10 + i * 7;
                ui.painter().circle_filled(
                    glow_center,
                    r,
                    Color32::from_rgba_unmultiplied(
                        app.accent.r(),
                        app.accent.g(),
                        app.accent.b(),
                        a as u8,
                    ),
                );
            }

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_max_width((ui.available_width() - 130.0).max(320.0));

                    ui.horizontal(|ui| {
                        tag_badge(ui, "ФЛАГМАН 99SQUAD", app.accent);
                        ui.add_space(6.0);
                        tag_badge(ui, &format!("v{}", app.version), TEXT_SECONDARY);
                        ui.add_space(6.0);
                        tag_badge(
                            ui,
                            &format!("★ {:.1}", app.rating),
                            Color32::from_rgb(250, 204, 21),
                        );
                    });

                    ui.add_space(12.0);
                    ui.label(
                        RichText::new(app.name)
                            .size(28.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    ui.label(RichText::new(app.tagline).size(14.5).color(TEXT_SECONDARY));

                    ui.add_space(18.0);
                    if is_downloading_this {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&dl.3).size(12.5).strong().color(app.accent));
                        });
                        ui.add_space(6.0);
                        ui.allocate_ui(Vec2::new(300.0, 8.0), |ui| {
                            paint_progress_bar(ui, dl.2, app.accent, 7.0);
                        });
                    } else {
                        ui.horizontal(|ui| {
                            if app.beta_only {
                                if beta_pill(ui, "Бета-версия", Vec2::new(138.0, 38.0)).clicked() {
                                    action = Some(UiAction::BetaNotice(idx));
                                }
                            } else if app.installed {
                                if primary_pill(ui, "Запустить", Vec2::new(132.0, 38.0)).clicked() {
                                    action = Some(UiAction::Run(idx));
                                }
                            } else if primary_pill(ui, "Установить", Vec2::new(138.0, 38.0))
                                .clicked()
                            {
                                action = Some(UiAction::Install(idx));
                            }
                            ui.add_space(8.0);
                            if secondary_pill(ui, "Подробнее", Vec2::new(118.0, 38.0)).clicked() {
                                action = Some(UiAction::OpenDetails(idx));
                            }
                            ui.add_space(14.0);
                            ui.label(
                                RichText::new(format!(
                                    "{}  •  {} загрузок",
                                    app.size, app.downloads
                                ))
                                .size(12.5)
                                .color(TEXT_MUTED),
                            );
                        });
                    }
                });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(14.0);
                    paint_app_icon(ui, app.icon, app.accent, 88.0);
                });
            });
        });

    let r = frame.response.rect;
    ui.painter().line_segment(
        [
            Pos2::new(r.left() + 24.0, r.top() + 1.0),
            Pos2::new(r.right() - 24.0, r.top() + 1.0),
        ],
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(app.accent.r(), app.accent.g(), app.accent.b(), 90),
        ),
    );

    action
}

fn render_bento_card(
    ui: &mut egui::Ui,
    idx: usize,
    app: &AppInfo,
    dl: &(bool, Option<usize>, f32, String),
) -> Option<UiAction> {
    let mut action = None;
    let is_downloading_this = dl.0 && dl.1 == Some(idx);

    let hover_id = Id::new(("bento_hover", idx));
    let hover_t = ui.ctx().animate_bool_with_time(hover_id, false, 0.14);

    let bg = lerp_color(BG_CARD, BG_CARD_HOVER, hover_t);
    let border = lerp_color(
        BORDER_SUBTLE,
        Color32::from_rgba_unmultiplied(app.accent.r(), app.accent.g(), app.accent.b(), 140),
        hover_t,
    );

    let resp = Frame::none()
        .fill(bg)
        .rounding(Rounding::same(18.0))
        .stroke(Stroke::new(1.0_f32, border))
        .inner_margin(Margin::same(20.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());

            ui.horizontal(|ui| {
                paint_app_icon(ui, app.icon, app.accent, 46.0);
                ui.add_space(12.0);

                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(app.name)
                                .size(16.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        if app.beta_only {
                            ui.add_space(6.0);
                            tag_badge(ui, "BETA", AMBER_BETA);
                        } else if app.installed {
                            ui.add_space(6.0);
                            tag_badge(ui, "Установлено", GREEN_OK);
                        }
                    });
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!("{}  •  v{}", app.category, app.version))
                            .size(12.0)
                            .color(TEXT_MUTED),
                    );
                });

                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if app.beta_only {
                        tag_badge(ui, "Скоро", TEXT_SECONDARY);
                    } else {
                        tag_badge(ui, &format!("★ {:.1}", app.rating), TEXT_SECONDARY);
                    }
                });
            });

            ui.add_space(14.0);

            ui.allocate_ui(Vec2::new(ui.available_width(), 44.0), |ui| {
                ui.label(RichText::new(app.tagline).size(13.0).color(TEXT_SECONDARY));
            });

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(12.0);

            if is_downloading_this {
                let stage_label = if dl.3.starts_with("Распаковка") {
                    "Распаковка..."
                } else {
                    "Скачивание..."
                };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(stage_label)
                            .size(12.5)
                            .strong()
                            .color(app.accent),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(&dl.3).size(12.0).color(TEXT_SECONDARY));
                    });
                });
                ui.add_space(8.0);
                paint_progress_bar(ui, dl.2, app.accent, 6.0);
            } else {
                ui.horizontal(|ui| {
                    let footer_meta = if app.beta_only {
                        "В разработке".to_string()
                    } else {
                        format!("{}  •  {}", app.size, app.downloads)
                    };
                    ui.label(RichText::new(footer_meta).size(12.0).color(TEXT_MUTED));

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if app.beta_only {
                            if beta_pill(ui, "Бета-версия", Vec2::new(112.0, 32.0)).clicked() {
                                action = Some(UiAction::BetaNotice(idx));
                            }
                        } else if app.installed {
                            if primary_pill(ui, "Запустить", Vec2::new(102.0, 32.0)).clicked() {
                                action = Some(UiAction::Run(idx));
                            }
                            ui.add_space(6.0);
                            if danger_pill(ui, "Удалить", Vec2::new(78.0, 32.0)).clicked() {
                                action = Some(UiAction::Uninstall(idx));
                            }
                        } else if primary_pill(ui, "Скачать", Vec2::new(98.0, 32.0)).clicked() {
                            action = Some(UiAction::Install(idx));
                        }

                        ui.add_space(6.0);
                        if secondary_pill(ui, "Подробнее", Vec2::new(94.0, 32.0)).clicked() {
                            action = Some(UiAction::OpenDetails(idx));
                        }
                    });
                });
            }
        });

    let hovered = ui.rect_contains_pointer(resp.response.rect);
    let _ = ui.ctx().animate_bool_with_time(hover_id, hovered, 0.14);

    action
}

fn paint_app_icon(ui: &mut egui::Ui, kind: IconKind, accent: Color32, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    let rounding = Rounding::same(size * 0.26);

    p.rect_filled(
        rect,
        rounding,
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 26),
    );
    p.rect_stroke(
        rect,
        rounding,
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 95),
        ),
    );

    let c = rect.center();
    let s = size * 0.28;
    let stroke = Stroke::new((size * 0.045).max(1.8), accent);

    match kind {
        IconKind::Clicker => {
            p.circle_stroke(c, s * 0.82, stroke);
            p.circle_filled(c, s * 0.24, accent);
            p.line_segment(
                [Pos2::new(c.x - s * 1.15, c.y), Pos2::new(c.x - s * 0.52, c.y)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x + s * 0.52, c.y), Pos2::new(c.x + s * 1.15, c.y)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x, c.y - s * 1.15), Pos2::new(c.x, c.y - s * 0.52)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x, c.y + s * 0.52), Pos2::new(c.x, c.y + s * 1.15)],
                stroke,
            );
        }
        IconKind::Sound => {
            let heights = [0.45, 0.95, 1.35, 0.85, 0.5];
            let bar_w = (size * 0.065).max(2.6);
            let gap = bar_w * 1.85;
            let start_x = c.x - gap * 2.0;
            for (i, h) in heights.iter().enumerate() {
                let x = start_x + i as f32 * gap;
                let half_h = s * 0.65 * h;
                let r = Rect::from_center_size(Pos2::new(x, c.y), Vec2::new(bar_w, half_h * 2.0));
                p.rect_filled(r, Rounding::same(bar_w * 0.5), accent);
            }
        }
        IconKind::Core => {
            let top = Pos2::new(c.x, c.y - s * 1.05);
            let right = Pos2::new(c.x + s * 1.05, c.y);
            let bottom = Pos2::new(c.x, c.y + s * 1.05);
            let left = Pos2::new(c.x - s * 1.05, c.y);
            p.line_segment([top, right], stroke);
            p.line_segment([right, bottom], stroke);
            p.line_segment([bottom, left], stroke);
            p.line_segment([left, top], stroke);
            p.circle_filled(c, s * 0.34, accent);
        }
    }
}

fn paint_progress_bar(ui: &mut egui::Ui, progress: f32, accent: Color32, height: f32) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let rounding = Rounding::same(height * 0.5);
    ui.painter().rect_filled(rect, rounding, BG_SURFACE);

    let fill_w = (width * progress.clamp(0.03, 1.0)).max(height);
    let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, height));
    ui.painter().rect_filled(fill_rect, rounding, accent);
}

fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired = Vec2::new(46.0, 26.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }

    let anim = ui.ctx().animate_bool_with_time(resp.id, *on, 0.16);
    let track_color = lerp_color(BG_SURFACE_HOVER, GREEN_OK, anim);
    ui.painter()
        .rect_filled(rect, Rounding::same(13.0), track_color);
    ui.painter().rect_stroke(
        rect,
        Rounding::same(13.0),
        Stroke::new(1.0_f32, lerp_color(BORDER_BRIGHT, GREEN_OK, anim)),
    );

    let knob_x = rect.left() + 13.0 + anim * (rect.width() - 26.0);
    ui.painter()
        .circle_filled(Pos2::new(knob_x, rect.center().y), 9.5, Color32::WHITE);

    resp
}

fn tag_badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    Frame::none()
        .fill(Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            22,
        ))
        .rounding(Rounding::same(99.0))
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 65),
        ))
        .inner_margin(Margin::symmetric(9.0, 2.5))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).strong().color(color));
        });
}

fn category_chip(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label)
            .size(12.5)
            .strong()
            .color(if active { CTA_TEXT_DARK } else { TEXT_SECONDARY }),
    )
    .fill(if active { CTA_WHITE } else { BG_CARD })
    .stroke(if active {
        Stroke::NONE
    } else {
        Stroke::new(1.0_f32, BORDER_SUBTLE)
    })
    .rounding(Rounding::same(99.0))
    .min_size(Vec2::new(0.0, 32.0));

    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn primary_pill(ui: &mut egui::Ui, text: &str, min_size: Vec2) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(text)
            .size(13.0)
            .strong()
            .color(CTA_TEXT_DARK),
    )
    .fill(CTA_WHITE)
    .rounding(Rounding::same(99.0))
    .min_size(min_size);

    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        let r = resp.rect;
        ui.painter()
            .rect_stroke(r, Rounding::same(99.0), Stroke::new(1.0_f32, CTA_WHITE_HOVER));
    }
    resp
}

fn secondary_pill(ui: &mut egui::Ui, text: &str, min_size: Vec2) -> egui::Response {
    let btn = egui::Button::new(RichText::new(text).size(12.5).color(TEXT_PRIMARY))
        .fill(BG_SURFACE)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(Rounding::same(99.0))
        .min_size(min_size);

    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn beta_pill(ui: &mut egui::Ui, text: &str, min_size: Vec2) -> egui::Response {
    let btn = egui::Button::new(RichText::new(text).size(12.5).strong().color(AMBER_BETA))
        .fill(Color32::from_rgba_unmultiplied(245, 158, 11, 20))
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(245, 158, 11, 85),
        ))
        .rounding(Rounding::same(99.0))
        .min_size(min_size);

    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn pill_ghost_button(ui: &mut egui::Ui, text: &str, min_size: Vec2) -> egui::Response {
    let btn = egui::Button::new(RichText::new(text).size(12.0).color(TEXT_SECONDARY))
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(Rounding::same(99.0))
        .min_size(min_size);

    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn danger_pill(ui: &mut egui::Ui, text: &str, min_size: Vec2) -> egui::Response {
    let btn = egui::Button::new(RichText::new(text).size(12.5).color(RED_ERR))
        .fill(Color32::from_rgba_unmultiplied(239, 68, 68, 18))
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(239, 68, 68, 70),
        ))
        .rounding(Rounding::same(99.0))
        .min_size(min_size);

    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    resp
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round() as u8 };
    Color32::from_rgba_unmultiplied(
        mix(a.r(), b.r()),
        mix(a.g(), b.g()),
        mix(a.b(), b.b()),
        mix(a.a(), b.a()),
    )
}

fn find_installed_exe(download_root: &Path, app_id: &str, file_name: &str) -> Option<PathBuf> {
    if file_name.is_empty() {
        return None;
    }

    let direct = download_root.join(file_name);
    if direct.is_file() {
        return Some(direct);
    }

    let app_dir = download_root.join(app_id);
    if app_dir.is_dir() {
        if let Some(exact) = find_file_recursive(&app_dir, file_name, 4) {
            return Some(exact);
        }
        if let Some(any_exe) = find_any_exe_recursive(&app_dir, 4) {
            return Some(any_exe);
        }
    }

    None
}

fn find_file_recursive(dir: &Path, target_name: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.eq_ignore_ascii_case(target_name) {
                    return Some(path);
                }
            }
        } else if path.is_dir() {
            subdirs.push(path);
        }
    }

    for sub in subdirs {
        if let Some(found) = find_file_recursive(&sub, target_name, depth - 1) {
            return Some(found);
        }
    }

    None
}

fn find_any_exe_recursive(dir: &Path, depth: usize) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if ext.eq_ignore_ascii_case("exe") {
                    return Some(path);
                }
            }
        } else if path.is_dir() {
            subdirs.push(path);
        }
    }

    for sub in subdirs {
        if let Some(found) = find_any_exe_recursive(&sub, depth - 1) {
            return Some(found);
        }
    }

    None
}

fn is_zip_file(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    if f.read_exact(&mut magic).is_err() {
        return false;
    }
    magic == [0x50, 0x4B, 0x03, 0x04] || magic == [0x50, 0x4B, 0x05, 0x06]
}

fn extract_zip(
    archive_path: &Path,
    extract_dir: &Path,
    shared_state: &Arc<Mutex<DownloadState>>,
    ctx: &egui::Context,
) -> Result<(), String> {
    let file = File::open(archive_path).map_err(|e| e.to_string())?;
    let mut archive =
        ZipArchive::new(file).map_err(|e| format!("Не удалось открыть ZIP-архив: {}", e))?;
    let total = archive.len();

    if extract_dir.exists() {
        let _ = fs::remove_dir_all(extract_dir);
    }
    fs::create_dir_all(extract_dir).map_err(|e| e.to_string())?;

    for i in 0..total {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel_path) = entry.enclosed_name() else {
            continue;
        };
        let out_path = extract_dir.join(rel_path);

        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut outfile = File::create(&out_path).map_err(|e| e.to_string())?;
            io::copy(&mut entry, &mut outfile).map_err(|e| e.to_string())?;
        }

        {
            let mut state = shared_state.lock().unwrap();
            state.progress = if total > 0 {
                (i + 1) as f32 / total as f32
            } else {
                1.0
            };
            state.status = format!("Распаковка: {} / {}", i + 1, total);
        }
        ctx.request_repaint();
    }

    Ok(())
}

fn download_and_install(
    url: &str,
    download_dir: &Path,
    app_id: &str,
    file_name: &str,
    shared_state: &Arc<Mutex<DownloadState>>,
    ctx: &egui::Context,
) -> Result<bool, String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
        .build()
        .map_err(|e| e.to_string())?;

    let mut response = client.get(url).send().map_err(|e| e.to_string())?;

    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }

    let total_size = response.content_length().unwrap_or(0);
    let temp_path = download_dir.join(format!("{}.part", app_id));

    let download_result = (|| -> Result<(), String> {
        let mut file = File::create(&temp_path).map_err(|e| e.to_string())?;
        let mut downloaded: u64 = 0;
        let mut buffer = [0u8; 65536];

        loop {
            let bytes_read = response.read(&mut buffer).map_err(|e| e.to_string())?;
            if bytes_read == 0 {
                break;
            }
            file.write_all(&buffer[..bytes_read])
                .map_err(|e| e.to_string())?;
            downloaded += bytes_read as u64;

            let mut state = shared_state.lock().unwrap();
            if total_size > 0 {
                state.progress = (downloaded as f32 / total_size as f32).clamp(0.0, 1.0);
                state.status = format!(
                    "{:.1} / {:.1} МБ",
                    downloaded as f64 / 1_048_576.0,
                    total_size as f64 / 1_048_576.0
                );
            } else {
                state.status = format!("{:.1} МБ", downloaded as f64 / 1_048_576.0);
            }
            drop(state);
            ctx.request_repaint();
        }
        Ok(())
    })();

    if let Err(err) = download_result {
        let _ = fs::remove_file(&temp_path);
        return Err(err);
    }

    let url_looks_zip = url
        .split('?')
        .next()
        .unwrap_or(url)
        .to_lowercase()
        .ends_with(".zip");

    if is_zip_file(&temp_path) || url_looks_zip {
        let extract_dir = download_dir.join(app_id);
        let extract_res = extract_zip(&temp_path, &extract_dir, shared_state, ctx);
        let _ = fs::remove_file(&temp_path);
        extract_res?;
        Ok(true)
    } else {
        let final_path = download_dir.join(file_name);
        let _ = fs::remove_file(&final_path);
        fs::rename(&temp_path, &final_path).map_err(|e| e.to_string())?;
        Ok(false)
    }
}

fn load_settings() -> Settings {
    if let Ok(content) = fs::read_to_string(SETTINGS_FILE) {
        if let Ok(parsed) = serde_json::from_str::<Settings>(&content) {
            return parsed;
        }
    }
    Settings::default()
}

fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    if let Ok(bytes) = fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), FontData::from_owned(bytes));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe_ui".to_owned());
    }

    if let Ok(bytes) = fs::read(r"C:\Windows\Fonts\seguiemj.ttf") {
        fonts
            .font_data
            .insert("segoe_emoji".to_owned(), FontData::from_owned(bytes));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .push("segoe_emoji".to_owned());
    }

    ctx.set_fonts(fonts);
}

fn configure_visuals(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_CANVAS;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.bg_fill = BG_SURFACE;
    visuals.widgets.inactive.rounding = Rounding::same(10.0);
    visuals.widgets.hovered.bg_fill = BG_SURFACE_HOVER;
    visuals.widgets.hovered.rounding = Rounding::same(10.0);
    visuals.widgets.active.bg_fill = Color32::from_rgb(48, 48, 62);
    visuals.widgets.active.rounding = Rounding::same(10.0);
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(248, 250, 252, 40);
    visuals.selection.stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    ctx.set_visuals(visuals);
}

fn build_apps_data() -> Vec<AppInfo> {
    vec![
        AppInfo {
            id: "dexter_assistant",
            name: "Помощник Декстер",
            tagline: "Флагманская система голосового управления: 500+ приложений, умный дом IoT и глубокий контекст.",
            version: "4.2.0",
            description: "Мощнейший голосовой помощник для профессионального использования. Флагманский продукт 99SQUAD STUDIO — продвинутая система голосового управления с глубокой интеграцией современных технологий. Предназначен для пользователей, которые требуют максимальной производительности и автоматизации от своего компьютера.\n\nПремиум-функционал:\n• Управление 500+ приложениями и играми\n• Интеграция с IoT устройствами умного дома\n• Продвинутое понимание контекста\n• Профессиональные инструменты автоматизации",
            category: "Голосовые помощники",
            rating: 5.0,
            downloads: "89K+",
            size: "512 MB",
            developer: "99SQUAD STUDIO",
            price: "Бесплатно",
            features: &[
                "Продвинутые технологии — глубокое машинное обучение",
                "Умный дом — интеграция с IoT устройствами",
                "Расширенная игровая поддержка — 500+ приложений",
                "Профессиональные сценарии — автоматизация рабочих процессов",
                "Мультиязычность — поддержка 5 языков",
                "Аналитика — детальная статистика использования",
                "Безопасность — локальная обработка конфиденциальных данных",
                "Максимальная производительность — оптимизация для мощных ПК",
                "Расширенное управление — сложные голосовые команды",
                "Самообучение — адаптация под стиль пользователя",
            ],
            requirements: &[
                "Windows 10/11 (x64)",
                "Микрофон",
                "16GB RAM",
                "SSD рекомендовано",
                "5GB свободного места",
                "Высокоскоростной интернет",
            ],
            file_name: "dexter_assistant.exe",
            download_url: "", // <--- ВСТАВЬ СЮДА ССЫЛКУ ДЛЯ ДЕКСТЕРА (.exe или .zip)
            accent: Color32::from_rgb(168, 85, 247),
            icon: IconKind::Core,
            beta_only: false,
            installed: false,
        },
        AppInfo {
            id: "auto_clicker",
            name: "Авто Кликер",
            tagline: "Гибкая автоматизация кликов, сценарии, горячие клавиши и фоновый режим для игр и рабочих задач.",
            version: "1.2.0",
            description: "Автоматический кликер для профессионального использования. Мощный инструмент для автоматизации любых задач, требующих повторяющихся кликов. Идеальное решение для геймеров, тестировщиков программного обеспечения и всех, кто хочет оптимизировать свою работу за компьютером.\n\nОсновные возможности:\n• Интеллектуальное распознавание элементов интерфейса\n• Запись и воспроизведение сложных сценариев кликов\n• Работа в фоновом режиме без вмешательства в пользовательский опыт\n• Поддержка всех популярных игр и приложений",
            category: "Автоматизация",
            rating: 4.8,
            downloads: "28K+",
            size: "68 MB",
            developer: "99SQUAD STUDIO",
            price: "Бесплатно",
            features: &[
                "Умное позиционирование — автоматическое определение координат",
                "Гибкие интервалы — от миллисекунд до нескольких часов",
                "Горячие клавиши — мгновенный запуск/остановка",
                "Несколько режимов — одиночные, множественные, циклические клики",
                "Сохранение профилей — быстрая загрузка настроек",
                "Совместимость — работает с любыми приложениями и играми",
                "Простой интерфейс — интуитивно понятное управление",
                "Оптимизация — минимальное потребление ресурсов",
            ],
            requirements: &[
                "Windows 10/11 (x64)",
                "2GB RAM",
                "DirectX 11",
                "50MB свободного места",
            ],
            file_name: "auto_clicker.exe",
            download_url: "", // <--- ВСТАВЬ СЮДА ССЫЛКУ ДЛЯ АВТО КЛИКЕРА (.exe или .zip)
            accent: Color32::from_rgb(16, 185, 129),
            icon: IconKind::Clicker,
            beta_only: false,
            installed: false,
        },
        AppInfo {
            id: "sound_vault",
            name: "SoundVault",
            tagline: "Библиотека звуков, быстрый саундборд и локальное хранилище аудио от 99SQUAD STUDIO.",
            version: "0.1 BETA",
            description: "SoundVault — новое аудио-приложение от 99SQUAD STUDIO для удобного хранения, организации и мгновенного воспроизведения звуков, треков и сэмплов прямо на ПК.\n\nСейчас приложение находится на стадии закрытого бета-тестирования. Загрузка откроется сразу после выхода первого публичного билда.",
            category: "Аудио",
            rating: 5.0,
            downloads: "Скоро",
            size: "—",
            developer: "99SQUAD STUDIO",
            price: "Бесплатно",
            features: &[
                "Локальное хранилище — быстрый доступ к коллекциям звуков и треков",
                "Горячие клавиши — мгновенное воспроизведение в играх и звонках",
                "Умная сортировка — теги, плейлисты и мгновенный поиск",
                "Минимальная нагрузка — лёгкая работа в фоне без просадок FPS",
            ],
            requirements: &[
                "Windows 10/11 (x64)",
                "2GB RAM",
                "Аудиоустройство",
            ],
            file_name: "sound_vault.exe",
            download_url: "",
            accent: Color32::from_rgb(56, 189, 248),
            icon: IconKind::Sound,
            beta_only: true,
            installed: false,
        },
    ]
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("99SQUAD STUDIO")
            .with_inner_size([1320.0, 820.0])
            .with_min_inner_size([960.0, 640.0]),
        ..Default::default()
    };

    eframe::run_native(
        "99SQUAD STUDIO",
        options,
        Box::new(|cc| Ok(Box::new(StudioLauncher::new(cc)))),
    )
}
