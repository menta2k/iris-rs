//! A lost connection or Ctrl-C must not end a command while PostgreSQL is stopped.

use tokio::signal::unix::{signal, Signal, SignalKind};

/// `println!`, which does not end the command if nobody can read it any more.
macro_rules! say {
    ($($text:tt)*) => {{
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), $($text)*);
    }};
}
pub(super) use say;

/// While it lives, and after that too, these signals do nothing.
pub struct Signals(#[allow(dead_code)] Vec<Signal>);

impl Signals {
    pub fn ignore() -> Result<Self, String> {
        let kinds = [
            SignalKind::hangup(),
            SignalKind::interrupt(),
            SignalKind::terminate(),
        ];
        let all = kinds.into_iter().map(signal).collect::<Result<_, _>>();
        all.map(Self).map_err(|e| format!("signals: {e}"))
    }
}
