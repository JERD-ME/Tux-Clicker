//! The message bus of the desktop (D-Bus), for its portal and for KDE's shortcuts.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use zbus::blocking::{Connection, MessageIterator, connection::Builder};
use zbus::message::{Message, Type};
use zbus::zvariant::DynamicType;

use crate::base::{Res, Trouble, failed, hold};

impl From<zbus::Error> for Trouble {
    fn from(e: zbus::Error) -> Trouble {
        Trouble::Failed(match e {
            zbus::Error::MethodError(name, text, _) => text.unwrap_or_else(|| name.to_string()).into(),
            zbus::Error::InputOutput(e) if e.kind() == std::io::ErrorKind::TimedOut => "The desktop doesn't answer.".into(),
            e => e.to_string().into(),
        })
    }
}

impl From<zbus::zvariant::Error> for Trouble {
    fn from(e: zbus::zvariant::Error) -> Trouble {
        Trouble::Failed(say!("The desktop sent something unreadable: {e}", e = e))
    }
}

/// One connection. Desktops forget everything they allowed it when it is closed.
pub struct Bus {
    pub line: Connection,
    signals: Mutex<Receiver<Message>>,
}

impl Bus {
    pub fn new() -> Res<Bus> {
        Bus::patient(Duration::from_secs(25))
    }

    /// So long it waits for each answer.
    pub fn patient(patience: Duration) -> Res<Bus> {
        let line = Builder::session().and_then(|b| b.method_timeout(patience).build()).map_err(|e| Trouble::Failed(say!("The desktop's message bus doesn't answer ({e}).", e = e)))?;
        let all = MessageIterator::from(&line);
        let (give, signals) = channel();
        std::thread::Builder::new().name("bus".into()).spawn(move || {
            for message in all {
                let Ok(message) = message else { break };
                if message.message_type() == Type::Signal && give.send(message).is_err() {
                    break;
                }
            }
        })?;
        Ok(Bus { line, signals: Mutex::new(signals) })
    }

    pub fn call<B: serde::Serialize + DynamicType>(&self, to: &str, path: &str, interface: &str, method: &str, body: &B) -> Res<Message> {
        Ok(self.line.call_method(Some(to), path, Some(interface), method, body)?)
    }

    /// From now on, signals that fit to this rule come in.
    pub fn listen(&self, rule: &str) -> Res<()> {
        self.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "AddMatch", &rule)?;
        Ok(())
    }

    /// The next signal. None: nothing came in that time. An error: the connection has ended.
    pub fn next(&self, patience: Option<Duration>) -> Res<Option<Message>> {
        match patience {
            None => hold(&self.signals).recv().map(Some).or_else(|_| failed("The connection to the desktop ended.")),
            Some(time) => match hold(&self.signals).recv_timeout(time) {
                Ok(message) => Ok(Some(message)),
                Err(RecvTimeoutError::Timeout) => Ok(None),
                Err(RecvTimeoutError::Disconnected) => failed("The connection to the desktop ended."),
            },
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", &name).ok().and_then(|m| m.body().deserialize::<bool>().ok()).unwrap_or(false)
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.line.clone().close(); // it also ends the thread, and whoever waits for a signal
    }
}

/// The member of a message, such as "Activated".
pub fn member(message: &Message) -> String {
    message.header().member().map(|m| m.to_string()).unwrap_or_default()
}
