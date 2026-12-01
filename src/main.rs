#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use egui::{Color32, Pos2, Rect, RichText, Rounding, Stroke, Vec2};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

// Палитра Liquid Glass
const BG_DEEP: Color32 = Color32::from_rgb(6, 9, 16);
const ACCENT: Color32 = Color32::from_rgb(52, 211, 153);       // Изумрудный неон
const ACCENT_CYAN: Color32 = Color32::from_rgb(56, 189, 248);  // Небесный блик
const ACCENT_INDIGO: Color32 = Color32::from_rgb(99, 102, 241); // Глубокий индиго

const GLASS_PANEL: Color32 = Color32::from_rgba_unmultiplied(18, 24, 38, 155);
const GLASS_CARD: Color32 = Color32::from_rgba_unmultiplied(24, 32, 48, 145);
const GLASS_CARD_HOVER: Color32 = Color32::from_rgba_unmultiplied(34, 45, 66, 175);
const GLASS_SURFACE: Color32 = Color32::from_rgba_unmultiplied(255, 255, 255, 14);
const GLASS_BORDER: Color32 = Color32::from_rgba_unmultiplied(255, 255, 255, 34);
const GLASS_BORDER_BRIGHT: Color32 = Color32::from_rgba_unmultiplied(255, 255, 255, 72);
const GLASS_HIGHLIGHT: Color32 = Color32::from_rgba_unmultiplied(255, 255, 255, 58);

const TEXT_PRIMARY: Color32 = Color32::from_rgb(245, 248, 255);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(168, 182, 204);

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

#[derive(Debug, Clone)]
struct AppInfo {
    name: &'static str,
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
    installed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Home,
    Installed,
    Settings,
}

#[derive(Default)]
struct DownloadState {
    in_progress: bool,
    app_name: String,
    progress: f32,
    status: String,
    completed_dialog: Option<(String, String)>,
}

enum UiAction {
    Install(usize),
    Run(usize),
    Uninstall(usize),
    OpenDetails(usize),
}

struct VoiceAppsStore {
    settings: Settings,
    apps: Vec<AppInfo>,
    current_view: View,
    view_anim_start: f64,
    search_query: String,
    selected_category: String,
    details_app_idx: Option<usize>,
    status_text: String,
    dialog: Option<(String, String)>,
    download_state: Arc<Mutex<DownloadState>>,
}

impl VoiceAppsStore {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_fonts(&cc.egui_ctx);
        configure_visuals(&cc.egui_ctx);

        let settings = load_settings();
        let mut store = Self {
            settings,
            apps: build_apps_data(),
            current_view: View::Home,
            view_anim_start: 0.0,
            search_query: String::new(),
            selected_category: "Все".to_string(),
            details_app_idx: None,
            status_text: "Готов к работе".to_string(),
            dialog: None,
            download_state: Arc::new(Mutex::new(DownloadState::default())),
        };
        store.refresh_installation_status();
        store
    }

    fn switch_view(&mut self, target: View, now: f64) {
        if self.current_view != target {
            self.current_view = target;
            self.view_anim_start = now;
            if target == View::Home || target == View::Installed {
                self.refresh_installation_status();
            }
        }
    }

    fn save_settings(&self) {
        if let Ok(json) = serde_json::to_string_pretty(&self.settings) {
            let _ = fs::write(SETTINGS_FILE, json);
        }
    }

    fn app_file_path(&self, file_name: &str) -> PathBuf {
        PathBuf::from(&self.settings.download_path).join(file_name)
    }

    fn refresh_installation_status(&mut self) {
        for app in &mut self.apps {
            let path = PathBuf::from(&self.settings.download_path).join(app.file_name);
            app.installed = path.exists();
        }
    }

    fn start_install(&mut self, idx: usize, ctx: &egui::Context) {
        {
            let state = self.download_state.lock().unwrap();
            if state.in_progress {
                self.dialog = Some((
                    "Загрузка уже идёт".to_string(),
                    format!("Дождитесь завершения установки «{}».", state.app_name),
                ));
                return;
            }
        }

        let app = &self.apps[idx];
        let app_name = app.name.to_string();
        let url = app.download_url.trim().to_string();
        let download_dir = PathBuf::from(&self.settings.download_path);
        let final_path = download_dir.join(app.file_name);

        if url.is_empty() || (!url.starts_with("https://") && !url.starts_with("http://")) {
            self.status_text = "Не задана прямая ссылка".to_string();
            self.dialog = Some((
                "Ошибка ссылки".to_string(),
                format!(
                    "Вставьте прямую ссылку на скачивание в поле download_url для «{}».",
                    app_name
                ),
            ));
            return;
        }

        if let Err(err) = fs::create_dir_all(&download_dir) {
            self.status_text = "Ошибка создания папки".to_string();
            self.dialog = Some((
                "Ошибка установки".to_string(),
                format!(
                    "Не удалось создать папку «{}»:\n{}",
                    download_dir.display(),
                    err
                ),
            ));
            return;
        }

        {
            let mut state = self.download_state.lock().unwrap();
            state.in_progress = true;
            state.app_name = app_name.clone();
            state.progress = 0.0;
            state.status = format!("Загрузка {}...", app_name);
            state.completed_dialog = None;
        }

        self.status_text = format!("Установка {}...", app_name);

        let shared_state = Arc::clone(&self.download_state);
        let repaint_ctx = ctx.clone();

        thread::spawn(move || {
            let result = download_direct_url(
                &url,
                &final_path,
                &app_name,
                &shared_state,
                &repaint_ctx,
            );

            let mut state = shared_state.lock().unwrap();
            state.in_progress = false;
            match result {
                Ok(()) => {
                    state.progress = 1.0;
                    state.status = format!("{} успешно установлен", app_name);
                    state.completed_dialog = Some((
                        "Установка завершена".to_string(),
                        format!("{} успешно установлен!", app_name),
                    ));
                }
                Err(err) => {
                    state.progress = 0.0;
                    state.status = "Ошибка загрузки".to_string();
                    state.completed_dialog = Some((
                        "Ошибка загрузки".to_string(),
                        format!("Не удалось скачать {}:\n{}", app_name, err),
                    ));
                }
            }
            repaint_ctx.request_repaint();
        });
    }

    fn run_app(&mut self, idx: usize) {
        let app = &self.apps[idx];
        let file_path = self.app_file_path(app.file_name);

        if !file_path.exists() {
            self.refresh_installation_status();
            self.status_text = "Файл приложения не найден".to_string();
            self.dialog = Some((
                "Ошибка запуска".to_string(),
                format!("Файл {} не найден.", file_path.display()),
            ));
            return;
        }

        match Command::new(&file_path).spawn() {
            Ok(_) => {
                self.status_text = format!("{} запущен", app.name);
            }
            Err(err) => {
                self.status_text = "Ошибка запуска".to_string();
                self.dialog = Some((
                    "Ошибка запуска".to_string(),
                    format!("Не удалось запустить {}:\n{}", app.name, err),
                ));
            }
        }
    }

    fn uninstall_app(&mut self, idx: usize) {
        let app_name = self.apps[idx].name.to_string();
        let file_path = self.app_file_path(self.apps[idx].file_name);

        if !file_path.exists() {
            self.refresh_installation_status();
            self.dialog = Some((
                "Ошибка удаления".to_string(),
                "Файл приложения не найден.".to_string(),
            ));
            return;
        }

        match fs::remove_file(&file_path) {
            Ok(_) => {
                self.apps[idx].installed = false;
                self.status_text = format!("{} удалён", app_name);
                self.dialog = Some((
                    "Удаление завершено".to_string(),
                    format!("{} успешно удалён!", app_name),
                ));
            }
            Err(err) => {
                self.status_text = "Ошибка удаления".to_string();
                self.dialog = Some((
                    "Ошибка удаления".to_string(),
                    format!("Не удалось удалить {}:\n{}", app_name, err),
                ));
            }
        }
    }

    fn handle_action(&mut self, action: UiAction, ctx: &egui::Context) {
        match action {
            UiAction::Install(idx) => self.start_install(idx, ctx),
            UiAction::Run(idx) => self.run_app(idx),
            UiAction::Uninstall(idx) => self.uninstall_app(idx),
            UiAction::OpenDetails(idx) => self.details_app_idx = Some(idx),
        }
    }

    fn render_header(&mut self, ctx: &egui::Context, now: f64) {
        egui::TopBottomPanel::top("header")
            .exact_height(76.0)
            .frame(
                egui::Frame::none()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(egui::Margin {
                        left: 18.0,
                        right: 18.0,
                        top: 14.0,
                        bottom: 4.0,
                    }),
            )
            .show(ctx, |ui| {
                let resp = glass_frame(GLASS_PANEL, 18.0, GLASS_BORDER)
                    .inner_margin(egui::Margin::symmetric(20.0, 10.0))
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            let pulse = 0.65 + 0.35 * (now * 2.2).sin().abs() as f32;
                            let (dot_rect, _) = ui.allocate_exact_size(
                                Vec2::new(14.0, 14.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().circle_filled(
                                dot_rect.center(),
                                7.0,
                                Color32::from_rgba_unmultiplied(
                                    ACCENT.r(),
                                    ACCENT.g(),
                                    ACCENT.b(),
                                    (pulse * 75.0) as u8,
                                ),
                            );
                            ui.painter().circle_filled(dot_rect.center(), 4.0, ACCENT);

                            ui.add_space(6.0);
                            ui.label(
                                RichText::new("99SQUAD STUDIO")
                                    .size(18.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.add_space(8.0);
                            glass_pill(ui, LAUNCHER_VERSION, ACCENT);

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if glass_button(ui, "YouTube", Vec2::new(98.0, 32.0)).clicked()
                                    {
                                        let _ = open::that("https://www.youtube.com/@Ha1ne99");
                                    }
                                    ui.add_space(8.0);
                                    if glass_button(ui, "Telegram", Vec2::new(104.0, 32.0))
                                        .clicked()
                                    {
                                        let _ = open::that("https://t.me/deveddevedsquad");
                                    }
                                },
                            );
                        });
                    });

                paint_specular_top(ui, resp.response.rect, 18.0);
            });
    }

    fn render_sidebar(&mut self, ctx: &egui::Context, now: f64) {
        let installed_count = self.apps.iter().filter(|a| a.installed).count();

        egui::SidePanel::left("navigation")
            .exact_width(252.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(egui::Margin {
                        left: 18.0,
                        right: 6.0,
                        top: 10.0,
                        bottom: 10.0,
                    }),
            )
            .show(ctx, |ui| {
                let panel_resp = glass_frame(GLASS_PANEL, 20.0, GLASS_BORDER)
                    .inner_margin(egui::Margin::same(16.0))
                    .show(ui, |ui| {
                        ui.set_min_height(ui.available_height());

                        ui.label(
                            RichText::new("НАВИГАЦИЯ")
                                .size(11.0)
                                .strong()
                                .color(TEXT_SECONDARY),
                        );
                        ui.add_space(12.0);

                        let nav_items = [
                            ("Каталог", View::Home, None),
                            ("Установленные", View::Installed, Some(installed_count)),
                            ("Настройки", View::Settings, None),
                        ];

                        for (label, target, count) in nav_items {
                            let is_active = self.current_view == target;
                            let active_anim = ctx.animate_bool_with_time(
                                egui::Id::new(("lg_nav", label)),
                                is_active,
                                0.2,
                            );

                            let fill = Color32::from_rgba_unmultiplied(
                                255,
                                255,
                                255,
                                (10.0 + active_anim * 22.0) as u8,
                            );
                            let border = if is_active {
                                Stroke::new(
                                    1.0,
                                    Color32::from_rgba_unmultiplied(
                                        ACCENT.r(),
                                        ACCENT.g(),
                                        ACCENT.b(),
                                        150,
                                    ),
                                )
                            } else {
                                Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 14))
                            };

                            let item_resp = egui::Frame::none()
                                .fill(fill)
                                .rounding(Rounding::same(14.0))
                                .stroke(border)
                                .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        if active_anim > 0.02 {
                                            let (bar, _) = ui.allocate_exact_size(
                                                Vec2::new(4.0, 18.0 * active_anim),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                bar,
                                                Rounding::same(2.0),
                                                ACCENT,
                                            );
                                            ui.add_space(4.0);
                                        }
                                        ui.label(
                                            RichText::new(label).size(14.0).strong().color(
                                                if is_active {
                                                    TEXT_PRIMARY
                                                } else {
                                                    TEXT_SECONDARY
                                                },
                                            ),
                                        );
                                        if let Some(c) = count {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    glass_pill(ui, &c.to_string(), ACCENT);
                                                },
                                            );
                                        }
                                    });
                                });

                            let click = ui.interact(
                                item_resp.response.rect,
                                egui::Id::new(("lg_nav_click", label)),
                                egui::Sense::click(),
                            );
                            if click.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            if click.clicked() {
                                self.switch_view(target, now);
                            }
                            ui.add_space(8.0);
                        }

                        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                            glass_frame(
                                Color32::from_rgba_unmultiplied(16, 185, 129, 24),
                                16.0,
                                Color32::from_rgba_unmultiplied(52, 211, 153, 80),
                            )
                            .inner_margin(egui::Margin::same(14.0))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.label(
                                    RichText::new("LIQUID GLASS UI")
                                        .size(11.0)
                                        .strong()
                                        .color(ACCENT),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new("Прямая загрузка с GitHub без подтверждений и лишних окон.")
                                        .size(11.5)
                                        .color(TEXT_SECONDARY),
                                );
                            });
                        });
                    });

                paint_specular_top(ui, panel_resp.response.rect, 20.0);
            });
    }

    fn render_status_bar(&mut self, ctx: &egui::Context) {
        let (in_progress, progress, dl_status) = {
            let state = self.download_state.lock().unwrap();
            (state.in_progress, state.progress, state.status.clone())
        };

        let left_text = if in_progress {
            dl_status
        } else {
            self.status_text.clone()
        };

        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(52.0)
            .frame(
                egui::Frame::none()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(egui::Margin {
                        left: 18.0,
                        right: 18.0,
                        top: 4.0,
                        bottom: 12.0,
                    }),
            )
            .show(ctx, |ui| {
                let resp = glass_frame(GLASS_PANEL, 16.0, GLASS_BORDER)
                    .inner_margin(egui::Margin::symmetric(18.0, 7.0))
                    .show(ui, |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.label(RichText::new(left_text).size(12.0).color(TEXT_SECONDARY));

                            if in_progress {
                                ui.add_space(14.0);
                                ui.add(
                                    egui::ProgressBar::new(progress)
                                        .desired_width(240.0)
                                        .rounding(Rounding::same(99.0))
                                        .show_percentage()
                                        .fill(ACCENT),
                                );
                            }

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "99SQUAD STUDIO  •  {}",
                                            LAUNCHER_VERSION
                                        ))
                                        .size(12.0)
                                        .color(TEXT_SECONDARY),
                                    );
                                },
                            );
                        });
                    });

                paint_specular_top(ui, resp.response.rect, 16.0);
            });
    }

    fn render_home(&mut self, ui: &mut egui::Ui, anim_t: f32) -> Option<UiAction> {
        let mut action = None;
        ui.add_space((1.0 - anim_t) * 14.0);

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("Каталог приложений")
                        .size(26.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(3.0);
                ui.label(
                    RichText::new("Голосовые ассистенты и инструменты автоматизации")
                        .size(14.0)
                        .color(TEXT_SECONDARY),
                );
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                glass_pill(ui, &format!("{} ПРОГРАММ", self.apps.len()), ACCENT_CYAN);
            });
        });

        ui.add_space(16.0);

        // Стеклянная панель поиска и фильтров
        let search_resp = glass_frame(GLASS_CARD, 18.0, GLASS_BORDER)
            .inner_margin(egui::Margin::symmetric(16.0, 12.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Поиск")
                            .size(13.0)
                            .strong()
                            .color(ACCENT_CYAN),
                    );
                    ui.add_space(8.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search_query)
                            .hint_text("Введите название, описание или категорию...")
                            .desired_width(ui.available_width() - 90.0)
                            .frame(false),
                    );
                    if !self.search_query.is_empty() && ui.small_button("Сброс").clicked() {
                        self.search_query.clear();
                    }
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);

                let categories = [
                    "Все",
                    "Автоматизация",
                    "Голосовой ввод",
                    "Голосовые помощники",
                ];

                ui.horizontal_wrapped(|ui| {
                    for cat in categories {
                        let active = self.selected_category == cat;
                        let btn = egui::Button::new(
                            RichText::new(cat)
                                .size(12.5)
                                .strong()
                                .color(if active {
                                    Color32::from_rgb(8, 16, 14)
                                } else {
                                    TEXT_SECONDARY
                                }),
                        )
                        .fill(if active { ACCENT } else { GLASS_SURFACE })
                        .stroke(if active {
                            Stroke::NONE
                        } else {
                            Stroke::new(1.0, GLASS_BORDER)
                        })
                        .rounding(Rounding::same(99.0))
                        .min_size(Vec2::new(0.0, 28.0));

                        let resp = ui.add(btn);
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            self.selected_category = cat.to_string();
                        }
                    }
                });
            });
        paint_specular_top(ui, search_resp.response.rect, 18.0);

        ui.add_space(16.0);

        let query = self.search_query.trim().to_lowercase();
        let filtered_indices: Vec<usize> = self
            .apps
            .iter()
            .enumerate()
            .filter(|(_, app)| {
                let cat_ok =
                    self.selected_category == "Все" || app.category == self.selected_category;
                let search_ok = query.is_empty()
                    || app.name.to_lowercase().contains(&query)
                    || app.description.to_lowercase().contains(&query)
                    || app.category.to_lowercase().contains(&query);
                cat_ok && search_ok
            })
            .map(|(i, _)| i)
            .collect();

        if filtered_indices.is_empty() {
            ui.add_space(70.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("Приложения не найдены")
                        .size(16.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Измените фильтр категории или поисковый запрос")
                        .size(13.0)
                        .color(TEXT_SECONDARY),
                );
            });
            return None;
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            for pair in filtered_indices.chunks(2) {
                ui.columns(2, |cols| {
                    if let Some(&idx0) = pair.first() {
                        if let Some(a) =
                            render_app_card(&mut cols[0], idx0, &self.apps[idx0], anim_t)
                        {
                            action = Some(a);
                        }
                    }
                    if let Some(&idx1) = pair.get(1) {
                        if let Some(a) =
                            render_app_card(&mut cols[1], idx1, &self.apps[idx1], anim_t)
                        {
                            action = Some(a);
                        }
                    }
                });
                ui.add_space(14.0);
            }
        });

        action
    }

    fn render_installed(&mut self, ui: &mut egui::Ui, anim_t: f32) -> Option<UiAction> {
        let mut action = None;
        ui.add_space((1.0 - anim_t) * 14.0);

        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("Установленные приложения")
                        .size(24.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(3.0);
                ui.label(
                    RichText::new(format!("Папка: {}", self.settings.download_path))
                        .size(13.0)
                        .color(TEXT_SECONDARY),
                );
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if glass_button(ui, "Открыть папку", Vec2::new(136.0, 34.0)).clicked() {
                    let _ = fs::create_dir_all(&self.settings.download_path);
                    let _ = open::that(&self.settings.download_path);
                }
            });
        });

        ui.add_space(18.0);

        let installed_indices: Vec<usize> = self
            .apps
            .iter()
            .enumerate()
            .filter(|(_, app)| app.installed)
            .map(|(i, _)| i)
            .collect();

        if installed_indices.is_empty() {
            ui.add_space(80.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("Установленных приложений пока нет")
                        .size(16.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Перейдите в «Каталог», чтобы скачать нужную программу")
                        .size(13.0)
                        .color(TEXT_SECONDARY),
                );
            });
            return None;
        }

        egui::ScrollArea::vertical().show(ui, |ui| {
            for idx in installed_indices {
                let app = &self.apps[idx];
                let card = glass_frame(GLASS_CARD, 18.0, GLASS_BORDER)
                    .inner_margin(egui::Margin::same(18.0))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(app.name)
                                    .size(17.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    glass_pill(ui, &format!("v{}", app.version), ACCENT);
                                },
                            );
                        });

                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!(
                                "{}  •  {}  •  {}",
                                app.size, app.developer, app.category
                            ))
                            .size(12.5)
                            .color(TEXT_SECONDARY),
                        );

                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            if accent_button(ui, "Запустить", Vec2::new(116.0, 34.0)).clicked() {
                                action = Some(UiAction::Run(idx));
                            }
                            ui.add_space(8.0);
                            if glass_button(ui, "Удалить", Vec2::new(100.0, 34.0)).clicked() {
                                action = Some(UiAction::Uninstall(idx));
                            }
                            ui.add_space(8.0);
                            if glass_button(ui, "Подробнее", Vec2::new(112.0, 34.0)).clicked() {
                                action = Some(UiAction::OpenDetails(idx));
                            }
                        });
                    });
                paint_specular_top(ui, card.response.rect, 18.0);
                ui.add_space(12.0);
            }
        });

        action
    }

    fn render_settings(&mut self, ui: &mut egui::Ui, anim_t: f32) {
        ui.add_space((1.0 - anim_t) * 14.0);

        ui.label(
            RichText::new("Настройки")
                .size(24.0)
                .strong()
                .color(TEXT_PRIMARY),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!("Версия лаунчера: {}", LAUNCHER_VERSION))
                .size(13.0)
                .color(TEXT_SECONDARY),
        );
        ui.add_space(20.0);

        let card = glass_frame(GLASS_CARD, 20.0, GLASS_BORDER)
            .inner_margin(egui::Margin::same(22.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());

                ui.label(
                    RichText::new("Папка для установки приложений")
                        .size(14.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.settings.download_path)
                            .desired_width(ui.available_width() - 104.0),
                    );
                    if glass_button(ui, "Обзор", Vec2::new(92.0, 32.0)).clicked() {
                        let mut dialog = rfd::FileDialog::new();
                        if Path::new(&self.settings.download_path).exists() {
                            dialog = dialog.set_directory(&self.settings.download_path);
                        }
                        if let Some(folder) = dialog.pick_folder() {
                            self.settings.download_path = folder.to_string_lossy().to_string();
                            self.refresh_installation_status();
                        }
                    }
                });

                ui.add_space(18.0);

                if ui
                    .checkbox(
                        &mut self.settings.auto_update,
                        RichText::new("Автоматически проверять обновления")
                            .size(14.0)
                            .color(TEXT_PRIMARY),
                    )
                    .changed()
                {
                    self.save_settings();
                }

                ui.add_space(20.0);

                if accent_button(ui, "Сохранить настройки", Vec2::new(196.0, 36.0)).clicked() {
                    self.save_settings();
                    self.refresh_installation_status();
                    self.status_text = "Настройки сохранены".to_string();
                    self.dialog = Some((
                        "Настройки".to_string(),
                        "Настройки успешно сохранены!".to_string(),
                    ));
                }
            });
        paint_specular_top(ui, card.response.rect, 20.0);
    }

    fn render_details_window(&mut self, ctx: &egui::Context) -> Option<UiAction> {
        let Some(idx) = self.details_app_idx else {
            return None;
        };

        let mut action = None;
        let mut open_window = true;
        let app = &self.apps[idx];

        egui::Window::new(format!("{} — Подробнее", app.name))
            .open(&mut open_window)
            .collapsible(false)
            .resizable(true)
            .default_size([740.0, 600.0])
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(Color32::from_rgba_unmultiplied(16, 22, 34, 235))
                    .stroke(Stroke::new(1.0, GLASS_BORDER_BRIGHT))
                    .rounding(Rounding::same(20.0))
                    .inner_margin(egui::Margin::same(22.0)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(app.name)
                                .size(22.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            glass_pill(
                                ui,
                                &format!("★ {:.1}  •  {}", app.rating, app.downloads),
                                ACCENT,
                            );
                        });
                    });

                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!(
                            "Версия {}  •  {}  •  {}  •  {}  •  {}",
                            app.version, app.size, app.developer, app.category, app.price
                        ))
                        .size(12.5)
                        .color(TEXT_SECONDARY),
                    );

                    ui.add_space(16.0);
                    ui.label(
                        RichText::new("Описание")
                            .size(14.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    glass_frame(GLASS_SURFACE, 14.0, GLASS_BORDER)
                        .inner_margin(egui::Margin::same(14.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(RichText::new(app.description).size(13.0).color(TEXT_PRIMARY));
                        });

                    ui.add_space(16.0);
                    ui.label(
                        RichText::new("Возможности")
                            .size(14.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    for feat in app.features {
                        ui.label(
                            RichText::new(format!("• {}", feat))
                                .size(13.0)
                                .color(TEXT_SECONDARY),
                        );
                    }

                    ui.add_space(16.0);
                    ui.label(
                        RichText::new("Системные требования")
                            .size(14.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    for req in app.requirements {
                        ui.label(
                            RichText::new(format!("• {}", req))
                                .size(13.0)
                                .color(TEXT_SECONDARY),
                        );
                    }

                    ui.add_space(20.0);
                    ui.horizontal(|ui| {
                        if app.installed {
                            if accent_button(ui, "Запустить", Vec2::new(130.0, 36.0)).clicked() {
                                action = Some(UiAction::Run(idx));
                            }
                            ui.add_space(8.0);
                            if glass_button(ui, "Удалить", Vec2::new(115.0, 36.0)).clicked() {
                                action = Some(UiAction::Uninstall(idx));
                            }
                        } else if accent_button(ui, "Скачать", Vec2::new(130.0, 36.0)).clicked() {
                            action = Some(UiAction::Install(idx));
                        }

                        if !app.download_url.is_empty() {
                            ui.add_space(8.0);
                            if glass_button(ui, "Ссылка", Vec2::new(100.0, 36.0)).clicked() {
                                let _ = open::that(app.download_url);
                            }
                        }
                    });
                });
            });

        if !open_window || action.is_some() {
            self.details_app_idx = None;
        }

        action
    }

    fn render_dialog(&mut self, ctx: &egui::Context) {
        let Some((title, message)) = self.dialog.clone() else {
            return;
        };

        let mut keep_open = true;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .fixed_size([420.0, 140.0])
            .frame(
                egui::Frame::window(&ctx.style())
                    .fill(Color32::from_rgba_unmultiplied(18, 24, 38, 240))
                    .stroke(Stroke::new(1.0, ACCENT))
                    .rounding(Rounding::same(18.0))
                    .inner_margin(egui::Margin::same(18.0)),
            )
            .show(ctx, |ui| {
                ui.label(RichText::new(message).size(14.0).color(TEXT_PRIMARY));
                ui.add_space(18.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if accent_button(ui, "ОК", Vec2::new(90.0, 32.0)).clicked() {
                        keep_open = false;
                    }
                });
            });

        if !keep_open {
            self.dialog = None;
        }
    }

    fn sync_download_events(&mut self) {
        let completed = {
            let mut state = self.download_state.lock().unwrap();
            if let Some(dialog) = state.completed_dialog.take() {
                Some((state.status.clone(), dialog))
            } else {
                None
            }
        };

        if let Some((status, dialog)) = completed {
            self.status_text = status;
            self.dialog = Some(dialog);
            self.refresh_installation_status();
        }
    }
}

impl eframe::App for VoiceAppsStore {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = ctx.input(|i| i.time);
        if self.view_anim_start == 0.0 {
            self.view_anim_start = now;
        }
        let anim_t = ((now - self.view_anim_start) / 0.24).clamp(0.0, 1.0) as f32;
        let eased_t = 1.0 - (1.0 - anim_t).powi(3);

        // Плавная анимация живого фона
        ctx.request_repaint();

        paint_liquid_background(ctx, now);
        self.sync_download_events();

        self.render_header(ctx, now);
        self.render_sidebar(ctx, now);
        self.render_status_bar(ctx);

        let mut pending_action = None;

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(egui::Margin {
                        left: 14.0,
                        right: 18.0,
                        top: 10.0,
                        bottom: 10.0,
                    }),
            )
            .show(ctx, |ui| match self.current_view {
                View::Home => pending_action = self.render_home(ui, eased_t),
                View::Installed => pending_action = self.render_installed(ui, eased_t),
                View::Settings => self.render_settings(ui, eased_t),
            });

        if let Some(modal_action) = self.render_details_window(ctx) {
            pending_action = Some(modal_action);
        }

        if let Some(action) = pending_action {
            self.handle_action(action, ctx);
        }

        self.render_dialog(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_settings();
    }
}

fn paint_liquid_background(ctx: &egui::Context, now: f64) {
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::background());
    painter.rect_filled(screen, Rounding::ZERO, BG_DEEP);

    let t = now as f32 * 0.35;
    let w = screen.width();
    let h = screen.height();

    let orbs = [
        (
            Pos2::new(
                screen.left() + w * (0.22 + 0.08 * t.sin()),
                screen.top() + h * (0.25 + 0.07 * (t * 0.8).cos()),
            ),
            340.0,
            ACCENT,
        ),
        (
            Pos2::new(
                screen.left() + w * (0.78 + 0.07 * (t * 0.9).cos()),
                screen.top() + h * (0.30 + 0.08 * (t * 1.1).sin()),
            ),
            380.0,
            ACCENT_CYAN,
        ),
        (
            Pos2::new(
                screen.left() + w * (0.52 + 0.09 * (t * 0.7).sin()),
                screen.top() + h * (0.82 + 0.06 * (t * 0.6).cos()),
            ),
            420.0,
            ACCENT_INDIGO,
        ),
    ];

    for (center, radius, color) in orbs {
        for layer in 0..5 {
            let factor = 1.0 - (layer as f32 * 0.17);
            let alpha = 10 + layer * 6;
            painter.circle_filled(
                center,
                radius * factor,
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha as u8),
            );
        }
    }
}

fn glass_frame(fill: Color32, rounding: f32, border: Color32) -> egui::Frame {
    egui::Frame::none()
        .fill(fill)
        .rounding(Rounding::same(rounding))
        .stroke(Stroke::new(1.0, border))
}

fn paint_specular_top(ui: &egui::Ui, rect: Rect, inset: f32) {
    let left = Pos2::new(rect.left() + inset, rect.top() + 1.0);
    let right = Pos2::new(rect.right() - inset, rect.top() + 1.0);
    if right.x > left.x {
        ui.painter()
            .line_segment([left, right], Stroke::new(1.0, GLASS_HIGHLIGHT));
    }
}

fn render_app_card(
    ui: &mut egui::Ui,
    idx: usize,
    app: &AppInfo,
    anim_t: f32,
) -> Option<UiAction> {
    let mut action = None;
    let card_id = egui::Id::new(("lg_card", idx));
    let hover_t = ui.ctx().animate_bool_with_time(card_id, false, 0.18);

    let bg = if hover_t > 0.4 {
        GLASS_CARD_HOVER
    } else {
        GLASS_CARD
    };
    let border = if hover_t > 0.4 {
        GLASS_BORDER_BRIGHT
    } else {
        GLASS_BORDER
    };

    ui.add_space((1.0 - anim_t) * 6.0);

    let resp = glass_frame(bg, 20.0, border)
        .inner_margin(egui::Margin::same(18.0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(app.name)
                        .size(17.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    glass_pill(ui, &format!("★ {:.1}", app.rating), ACCENT);
                });
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{}  •  v{}  •  {}",
                        app.category, app.version, app.size
                    ))
                    .size(12.0)
                    .color(TEXT_SECONDARY),
                );
                if app.installed {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        glass_pill(ui, "УСТАНОВЛЕНО", ACCENT);
                    });
                }
            });

            ui.add_space(12.0);

            let short_desc = app.description.split("\n\n").next().unwrap_or(app.description);
            glass_frame(GLASS_SURFACE, 14.0, Color32::from_rgba_unmultiplied(255, 255, 255, 20))
                .inner_margin(egui::Margin::same(12.0))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_min_height(64.0);
                    ui.label(RichText::new(short_desc).size(12.5).color(TEXT_PRIMARY));
                });

            ui.add_space(14.0);

            ui.horizontal(|ui| {
                if app.installed {
                    if accent_button(ui, "Запустить", Vec2::new(112.0, 34.0)).clicked() {
                        action = Some(UiAction::Run(idx));
                    }
                    ui.add_space(8.0);
                    if glass_button(ui, "Удалить", Vec2::new(96.0, 34.0)).clicked() {
                        action = Some(UiAction::Uninstall(idx));
                    }
                } else if accent_button(ui, "Скачать", Vec2::new(116.0, 34.0)).clicked() {
                    action = Some(UiAction::Install(idx));
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if glass_button(ui, "Подробнее", Vec2::new(108.0, 34.0)).clicked() {
                        action = Some(UiAction::OpenDetails(idx));
                    }
                });
            });
        });

    paint_specular_top(ui, resp.response.rect, 20.0);

    let is_hovered = ui.rect_contains_pointer(resp.response.rect);
    let _ = ui.ctx().animate_bool_with_time(card_id, is_hovered, 0.18);

    action
}

fn glass_pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::none()
        .fill(GLASS_SURFACE)
        .rounding(Rounding::same(99.0))
        .stroke(Stroke::new(1.0, GLASS_BORDER))
        .inner_margin(egui::Margin::symmetric(10.0, 3.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).strong().color(color));
        });
}

fn accent_button(ui: &mut egui::Ui, text: &str, min_size: Vec2) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(text)
            .size(13.0)
            .strong()
            .color(Color32::from_rgb(7, 18, 14)),
    )
    .fill(ACCENT)
    .rounding(Rounding::same(99.0))
    .min_size(min_size);

    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn glass_button(ui: &mut egui::Ui, text: &str, min_size: Vec2) -> egui::Response {
    let btn = egui::Button::new(RichText::new(text).size(13.0).color(TEXT_PRIMARY))
        .fill(GLASS_SURFACE)
        .stroke(Stroke::new(1.0, GLASS_BORDER))
        .rounding(Rounding::same(99.0))
        .min_size(min_size);

    let resp = ui.add(btn);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn download_direct_url(
    url: &str,
    final_path: &Path,
    app_name: &str,
    shared_state: &Arc<Mutex<DownloadState>>,
    ctx: &egui::Context,
) -> Result<(), String> {
    let client = reqwest::blocking::Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
        .build()
        .map_err(|e| e.to_string())?;

    let mut response = client.get(url).send().map_err(|e| e.to_string())?;

    if !response.status().is_success() {
        return Err(format!("Сервер вернул код {}", response.status()));
    }

    let total_size = response.content_length().unwrap_or(0);
    let temp_path = final_path.with_extension("part");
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
                "Загрузка {}: {:.1} / {:.1} МБ",
                app_name,
                downloaded as f64 / 1_048_576.0,
                total_size as f64 / 1_048_576.0
            );
        } else {
            state.status = format!(
                "Загрузка {}: {:.1} МБ",
                app_name,
                downloaded as f64 / 1_048_576.0
            );
        }
        drop(state);
        ctx.request_repaint();
    }

    drop(file);
    let _ = fs::remove_file(final_path);
    fs::rename(&temp_path, final_path).map_err(|e| e.to_string())?;

    Ok(())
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
    let mut fonts = egui::FontDefinitions::default();

    if let Ok(bytes) = fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe_ui".to_owned(), egui::FontData::from_owned(bytes));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe_ui".to_owned());
    }

    if let Ok(bytes) = fs::read(r"C:\Windows\Fonts\seguiemj.ttf") {
        fonts
            .font_data
            .insert("segoe_emoji".to_owned(), egui::FontData::from_owned(bytes));
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .push("segoe_emoji".to_owned());
    }

    ctx.set_fonts(fonts);
}

fn configure_visuals(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.window_fill = Color32::from_rgba_unmultiplied(18, 24, 38, 235);
    visuals.extreme_bg_color = Color32::from_rgba_unmultiplied(255, 255, 255, 16);
    visuals.widgets.inactive.bg_fill = GLASS_SURFACE;
    visuals.widgets.inactive.rounding = Rounding::same(12.0);
    visuals.widgets.hovered.bg_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 28);
    visuals.widgets.hovered.rounding = Rounding::same(12.0);
    visuals.widgets.active.bg_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 40);
    visuals.widgets.active.rounding = Rounding::same(12.0);
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke = Stroke::new(1.0, Color32::BLACK);
    ctx.set_visuals(visuals);
}

fn build_apps_data() -> Vec<AppInfo> {
    vec![
        AppInfo {
            name: "Авто Кликер",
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
            download_url: "https://github.com/YOUR_USER/YOUR_REPO/releases/download/v1.0/auto_clicker.exe",
            installed: false,
        },
        AppInfo {
            name: "Голосовой Ввод",
            version: "2.1.0",
            description: "Инновационная система голосового ввода с передовыми технологиями. Революционное приложение для преобразования речи в текст с использованием современных нейросетевых технологий. Распознает русскую речь с высокой точностью и автоматически форматирует текст согласно правилам грамматики.\n\nКлючевые преимущества:\n• Точность распознавания 98.7% для русского языка\n• Автоматическая пунктуация и капитализация\n• Поддержка специализированной лексики\n• Работа в режиме реального времени",
            category: "Голосовой ввод",
            rating: 4.9,
            downloads: "45K+",
            size: "156 MB",
            developer: "99SQUAD STUDIO",
            price: "Бесплатно",
            features: &[
                "Современная обработка — передовые технологии распознавания",
                "Высокая точность — 98.7% для русской речи",
                "Автопунктуация — умная расстановка знаков препинания",
                "Шумоподавление — четкое распознавание в любых условиях",
                "Форматирование — автоматическое оформление текста",
                "Голосовые команды — управление приложением голосом",
                "Словари — поддержка технических и специализированных терминов",
                "Мультиязычность — базовое распознавание английской речи",
                "Быстрый отклик — минимальная задержка при обработке",
            ],
            requirements: &[
                "Windows 10/11 (x64)",
                "Микрофон",
                "4GB RAM",
                "1GB свободного места",
                "Интернет-соединение",
            ],
            file_name: "voice_typing.exe",
            download_url: "https://github.com/YOUR_USER/YOUR_REPO/releases/download/v1.0/voice_typing.exe",
            installed: false,
        },
        AppInfo {
            name: "Помощник Сергей",
            version: "3.5.0",
            description: "Умный голосовой помощник с расширенными возможностями. Мощный голосовой ассистент, который превратит ваш компьютер в интеллектуальную рабочую станцию. Управляйте играми, приложениями и системными функциями с помощью простых голосовых команд на естественном языке.\n\nОсобенности системы:\n• Интеграция с 150+ популярными играми и приложениями\n• Контекстное понимание команд и запросов\n• Автоматизация рутинных системных задач\n• Расширенная поддержка мультимедиа",
            category: "Голосовые помощники",
            rating: 4.9,
            downloads: "67K+",
            size: "245 MB",
            developer: "99SQUAD STUDIO",
            price: "Бесплатно",
            features: &[
                "Игровая интеграция — управление 150+ играми",
                "Системные команды — полный контроль над ПК",
                "Умный поиск — быстрый доступ к информации",
                "Медиауправление — контроль музыки и видео",
                "Планировщик — автоматизация задач по расписанию",
                "Веб-навигация — голосовой поиск в интернете",
                "Уведомления — голосовые оповещения о событиях",
                "Контекстное понимание — запоминание предыдущих команд",
                "Кастомизация — настройка под ваши потребности",
            ],
            requirements: &[
                "Windows 10/11 (x64)",
                "Микрофон",
                "8GB RAM",
                "2GB свободного места",
                "Стабильный интернет",
            ],
            file_name: "sergey_assistant.exe",
            download_url: "https://github.com/YOUR_USER/YOUR_REPO/releases/download/v1.0/sergey_assistant.exe",
            installed: false,
        },
        AppInfo {
            name: "Помощник Декстер",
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
            download_url: "https://github.com/YOUR_USER/YOUR_REPO/releases/download/v1.0/dexter_assistant.exe",
            installed: false,
        },
    ]
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("99SQUAD STUDIO")
            .with_inner_size([1360.0, 800.0])
            .with_min_inner_size([1000.0, 650.0]),
        ..Default::default()
    };

    eframe::run_native(
        "99SQUAD STUDIO",
        options,
        Box::new(|cc| Ok(Box::new(VoiceAppsStore::new(cc)))),
    )
}
