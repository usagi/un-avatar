//! Pure-Rust native system tray controller (`tray-icon` + `muda`, zero `unsafe`).

use crate::backend::AppEvent;
use crate::i18n::{I18n, Msg};
use crate::icons::BrandArt;
use muda::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon as TrayIconImage, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use winit::event_loop::EventLoopProxy;

pub struct TrayController {
	icon: Option<TrayIcon>,
	locale_key: String,
}

impl TrayController {
	pub fn new(proxy: EventLoopProxy<AppEvent>) -> Self {
		let p_menu = proxy.clone();
		let show_id = MenuId::new("una.show");
		let stop_id = MenuId::new("una.stop_all");
		let quit_id = MenuId::new("una.quit");
		MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
			if ev.id == show_id {
				let _ = p_menu.send_event(AppEvent::TrayShow);
			} else if ev.id == stop_id {
				let _ = p_menu.send_event(AppEvent::TrayStopAll);
			} else if ev.id == quit_id {
				let _ = p_menu.send_event(AppEvent::TrayQuit);
			}
		}));
		TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
			if let TrayIconEvent::Click {
				button: MouseButton::Left,
				button_state: MouseButtonState::Up,
				..
			} = ev
			{
				let _ = proxy.send_event(AppEvent::TrayShow);
			}
		}));
		Self {
			icon: None,
			locale_key: String::new(),
		}
	}

	pub fn sync(&mut self, enabled: bool, brand: Option<&BrandArt>, i18n: &I18n, count: usize) {
		if !enabled {
			self.icon = None;
			return;
		}
		let loc = format!("{}-{count}", i18n.active_locale());
		if self.icon.is_some() && self.locale_key == loc {
			return;
		}
		let menu = Menu::new();
		let show_label = if i18n.is_japanese() {
			"U.N. Avatar を表示"
		} else {
			"Show U.N. Avatar"
		};
		let quit_label = if i18n.is_japanese() { "終了" } else { "Quit" };
		let _ = menu.append(&MenuItem::with_id("una.show", show_label, true, None));
		let stop = format!("{} ({count})", i18n.tr(Msg::AppStopAll));
		let _ = menu.append(&MenuItem::with_id("una.stop_all", stop, count > 0, None));
		let _ = menu.append(&PredefinedMenuItem::separator());
		let _ = menu.append(&MenuItem::with_id("una.quit", quit_label, true, None));

		let mut builder = TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip("U.N. Avatar");
		if let Some(art) = brand {
			if let Ok(img) = TrayIconImage::from_rgba(art.rgba.clone(), art.width as u32, art.height as u32) {
				builder = builder.with_icon(img);
			}
		}
		if let Ok(tray) = builder.build() {
			self.icon = Some(tray);
			self.locale_key = loc;
		}
	}
}
