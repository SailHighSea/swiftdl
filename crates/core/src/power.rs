//! Sleeping or shutting down once all downloads finish: the countdown before
//! it, and the system command for it. The manager runs them.

use std::process::Command;

/// Long enough to notice, come back to the computer and cancel.
const SECONDS: u32 = 60;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Sleep,
    Shutdown,
}

impl Action {
    pub fn from_setting(s: &str) -> Option<Self> {
        match s {
            "sleep" => Some(Self::Sleep),
            "shutdown" => Some(Self::Shutdown),
            _ => None,
        }
    }

    pub fn setting(self) -> &'static str {
        match self {
            Self::Sleep => "sleep",
            Self::Shutdown => "shutdown",
        }
    }

    /// Does it at once: the countdown is SwiftDL's own, the same everywhere.
    pub fn command(self) -> Command {
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            match self {
                Self::Sleep => ("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,1,0"]),
                Self::Shutdown => ("shutdown", &["/s", "/t", "0"]),
            }
        } else if cfg!(target_os = "macos") {
            match self {
                Self::Sleep => ("pmset", &["sleepnow"]),
                Self::Shutdown => ("osascript", &["-e", "tell app \"System Events\" to shut down"]),
            }
        } else {
            match self {
                Self::Sleep => ("systemctl", &["suspend"]),
                Self::Shutdown => ("systemctl", &["poweroff"]),
            }
        };
        let mut c = Command::new(program);
        c.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000); // no console window
        }
        c
    }
}

/// What the main window shows. It counts seconds it was awake for, not the
/// clock: a computer that slept through the rest must not shut down on waking.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Countdown {
    pub action: Action,
    pub left: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Wait,
    /// Something is downloading again.
    Busy,
    Go,
}

impl Countdown {
    pub fn new(action: Action) -> Self {
        Self { action, left: SECONDS }
    }

    /// One second passed.
    pub fn step(&mut self, idle: bool) -> Step {
        if !idle {
            return Step::Busy;
        }
        self.left = self.left.saturating_sub(1);
        if self.left == 0 { Step::Go } else { Step::Wait }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_a_full_minute() {
        let mut c = Countdown::new(Action::Shutdown);
        for _ in 0..59 {
            assert_eq!(c.step(true), Step::Wait);
        }
        assert_eq!(c.step(true), Step::Go);
    }

    #[test]
    fn a_new_download_stops_it() {
        let mut c = Countdown::new(Action::Sleep);
        assert_eq!(c.step(true), Step::Wait);
        assert_eq!(c.step(false), Step::Busy);
        // Even in the last second.
        c.left = 1;
        assert_eq!(c.step(false), Step::Busy);
    }

    #[test]
    fn only_sleep_and_shutdown_count_down() {
        for s in ["nothing", "close", "", "Shutdown"] {
            assert_eq!(Action::from_setting(s), None);
        }
        for a in [Action::Sleep, Action::Shutdown] {
            assert_eq!(Action::from_setting(a.setting()), Some(a));
        }
    }
}
