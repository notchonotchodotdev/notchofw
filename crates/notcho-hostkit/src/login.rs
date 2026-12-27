//! Launch at login (spec §15.6): the OS's own record that starts the app at login, behind a port
//! so the host's choice is tested with a fake. Windows keeps it under the user's Run key.

use std::io;

use crate::host_text::{HostText, Message};

/// The OS's record that starts the app at login.
pub trait LoginItem {
    fn is_on(&self) -> bool;
    fn set(&self, on: bool) -> io::Result<()>;
}

/// Turns launch at login on when it is off, or off; why the OS refused, in the user's words.
pub fn switch(item: &dyn LoginItem, text: &HostText) -> Option<String> {
    let error = item.set(!item.is_on()).err()?;
    let message = Message::new("settings-launch-at-login-failed").arg("error", error.to_string());
    Some(text.render(&message))
}
