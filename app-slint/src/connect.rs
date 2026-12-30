//! "Connect your phone" and "Connect an AI assistant", on the same backend
//! calls as the current app's.

use crate::app::{self, App};
use crate::{Connect, MainWindow, Prefs};
use slint::{ComponentHandle, Image};
use swiftdl_core::{mcp, phone};

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Kind {
    #[default]
    Phone,
    Assistant,
}

#[derive(Default)]
struct Page {
    title: &'static str,
    text: String,
    warning: &'static str,
    code: Option<Image>,
    address: String,
    command: String,
    config: String,
    button: &'static str,
}

const RESTART: &str = "SwiftDL needs to restart once to open the connection. Quit it from the tray and open it again.";

fn phone_page(link: phone::PhoneLink) -> Page {
    let mut page = Page { title: "Connect your phone", ..Default::default() };
    let code = link.qr.and_then(|svg| Image::load_from_svg_data(svg.as_bytes()).ok());
    match (link.state, code) {
        ("ready", Some(code)) => {
            page.code = Some(code);
            page.text = "Join the same Wi-Fi as this PC, point your phone's camera at the code and open the link.".into();
            page.address = link.url.unwrap_or_default();
            page.warning = "Anyone who scans this code on your Wi-Fi can control SwiftDL. To stop that, change the secret in Local API.";
        }
        ("restart", _) => page.text = RESTART.into(),
        ("offline", _) => page.text = "This PC doesn't seem to be on a network right now. Connect it to Wi-Fi or a cable, then try again.".into(),
        _ => {
            page.text = "Your phone opens a page from SwiftDL over your Wi-Fi: paste a link there and it downloads on this PC, and you can follow and pause downloads.".into();
            page.warning = "This turns on the Local API for your network, with a long random secret. Only do this on a network you trust: the connection isn't encrypted.";
            page.button = "Turn on and show the code";
        }
    }
    page
}

fn assistant_page(setup: mcp::Setup) -> Page {
    let mut page = Page { title: "Connect an AI assistant", ..Default::default() };
    match setup.state {
        "off" => {
            page.text = "An assistant like Claude can then download links for you and tell you how your downloads are going. Downloads run in SwiftDL as usual.".into();
            page.warning = "This turns on the Local API on this PC only, with a random secret.";
            page.button = "Turn on";
        }
        "restart" => page.text = RESTART.into(),
        _ => {
            page.command = format!("claude mcp add swiftdl -- \"{}\" --mcp", setup.exe);
            let config = serde_json::json!({ "mcpServers": { "swiftdl": { "command": setup.exe, "args": ["--mcp"] } } });
            page.config = serde_json::to_string_pretty(&config).unwrap_or_default();
        }
    }
    page
}

impl App {
    /// Shows one of the two dialogs; `turn_on` first switches on what it needs.
    pub fn connect(&mut self, kind: Kind, turn_on: bool) {
        self.connecting = kind;
        let page = match kind {
            Kind::Phone => phone_page(if turn_on { phone::connect(&self.mgr) } else { phone::status(&self.mgr) }),
            Kind::Assistant => assistant_page(mcp::setup(&self.mgr, turn_on)),
        };
        let c = self.main.global::<Connect>();
        c.set_title(page.title.into());
        c.set_text(page.text.into());
        c.set_warning(page.warning.into());
        c.set_has_code(page.code.is_some());
        c.set_code(page.code.unwrap_or_default());
        c.set_address(page.address.into());
        c.set_command(page.command.into());
        c.set_config(page.config.into());
        c.set_button(page.button.into());
        c.set_open(true);
        if turn_on {
            // Keep the open Settings form in step, or saving it would undo this.
            let s = self.mgr.settings();
            let p = self.main.global::<Prefs>();
            p.set_api_enabled(s.api_enabled);
            p.set_api_lan(s.api_lan);
            p.set_api_secret(s.api_secret.into());
        }
    }
}

pub fn wire(main: &MainWindow) {
    let c = main.global::<Connect>();
    c.on_press(|| {
        slint::Timer::single_shot(std::time::Duration::ZERO, || {
            app::with(|a| a.connect(a.connecting, true));
        });
    });
    c.on_copy(|text| {
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            app::with(|a| a.main.invoke_copy_text(text));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::{assistant_page, phone_page};
    use swiftdl_core::{mcp::Setup, phone::PhoneLink};

    #[test]
    fn each_state_says_what_to_do_next() {
        assert_eq!(phone_page(PhoneLink { state: "off", url: None, qr: None }).button, "Turn on and show the code");
        assert_eq!(phone_page(PhoneLink { state: "restart", url: None, qr: None }).button, "");
        // The backend's real code, so the preview is known to read it.
        let svg = swiftdl_core::phone::qr_svg("http://10.0.0.2:6800/#t=0123456789abcdef").unwrap();
        let ready = phone_page(PhoneLink { state: "ready", url: Some("http://10.0.0.2:6800/".into()), qr: Some(svg) });
        assert!(ready.code.is_some() && !ready.address.is_empty());
        assert_eq!(assistant_page(Setup { state: "off", exe: String::new() }).button, "Turn on");
    }

    #[test]
    fn the_assistant_settings_hold_a_windows_path() {
        let page = assistant_page(Setup { state: "ready", exe: r"C:\SwiftDL\SwiftDL.exe".into() });
        assert!(page.command.contains(r#""C:\SwiftDL\SwiftDL.exe" --mcp"#));
        let json: serde_json::Value = serde_json::from_str(&page.config).unwrap();
        assert_eq!(json["mcpServers"]["swiftdl"]["command"], r"C:\SwiftDL\SwiftDL.exe");
    }
}
