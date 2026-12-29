//! 割り当てる間だけ、MIDI の音を窓で受け取る。ふだんの切り替えはレンダラーが受け取る。

use crate::backend::{AppEvent, BackendEvent, Notice};
use midir::{Ignore, MidiInput, MidiInputConnection};
use std::sync::mpsc;
use std::time::Duration;
use winit::event_loop::EventLoopProxy;

/// 手放すと、受け取りをやめる。
pub struct Listening(#[allow(dead_code)] mpsc::Sender<()>);

/// 同じ機器を2つのプログラムで開けないことがあるので、レンダラーが手放すまで少し待つ。
const WAIT: Duration = Duration::from_millis(400);

pub fn listen(proxy: EventLoopProxy<AppEvent>) -> Listening {
	let (stop, stopped) = mpsc::channel::<()>();
	let _ = std::thread::Builder::new().name("un-avatar-midi".into()).spawn(move || {
		if stopped.recv_timeout(WAIT) != Err(mpsc::RecvTimeoutError::Timeout) {
			return;
		}
		let (open, failed) = connect(&proxy);
		for reason in &failed {
			let _ = proxy.send_event(AppEvent::Backend(BackendEvent::Log {
				level: "WARN".into(),
				text: format!("MIDI: {reason}"),
			}));
		}
		if open.is_empty() && !failed.is_empty() {
			let _ = proxy.send_event(AppEvent::Backend(BackendEvent::Notice(Notice::MidiFailed)));
		}
		let _ = stopped.recv();
		drop(open);
	});
	Listening(stop)
}

/// つながった機器と、開けなかった理由。機器がなければ、どちらも空。
fn connect(proxy: &EventLoopProxy<AppEvent>) -> (Vec<MidiInputConnection<()>>, Vec<String>) {
	let (mut open, mut failed) = (Vec::new(), Vec::new());
	let ports = match MidiInput::new("un-avatar") {
		Ok(input) => input.ports(),
		Err(e) => return (open, vec![e.to_string()]),
	};
	for port in ports {
		let mut input = match MidiInput::new("un-avatar") {
			Ok(input) => input,
			Err(e) => {
				failed.push(e.to_string());
				continue;
			}
		};
		input.ignore(Ignore::All);
		let proxy = proxy.clone();
		let heard = move |_: u64, message: &[u8], (): &mut ()| {
			if let Some((channel, note)) = pressed(message) {
				let _ = proxy.send_event(AppEvent::Backend(BackendEvent::MidiNote(channel, note)));
			}
		};
		match input.connect(&port, "un-avatar", heard, ()) {
			Ok(connection) => open.push(connection),
			Err(e) => failed.push(e.to_string()),
		}
	}
	(open, failed)
}

/// 音を押した知らせなら、チャンネル（1〜16）と音の番号。離した知らせは使わない。
fn pressed(message: &[u8]) -> Option<(u8, u8)> {
	match *message {
		[status, note, velocity] if status & 0xf0 == 0x90 && velocity > 0 => Some(((status & 0x0f) + 1, note & 0x7f)),
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use super::pressed;

	#[test]
	fn only_a_pressed_note_counts() {
		assert_eq!(pressed(&[0x90, 0, 100]), Some((1, 0)));
		assert_eq!(pressed(&[0x9f, 127, 1]), Some((16, 127)));
		for other in [&[0x90, 60, 0][..], &[0x80, 60, 64], &[0xb0, 1, 1], &[0xf8]] {
			assert_eq!(pressed(other), None);
		}
	}
}
