//! A stand-in for GitHub on this PC, behind a proxy, so that nothing is asked on the internet.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde_json::{Value, json};

use crate::{Res, said};

/// Where the file of a release is. GitHub sends everybody on to another place, too.
pub const FILES: &str = "files.example.org";

/// A question: the server that the app wanted to reach, and the head of what it asked there.
#[derive(Clone, Debug)]
pub struct Question {
    pub server: String,
    pub head: String,
}

pub struct Answers {
    /// What GitHub says about the releases.
    pub code: u16,
    pub body: String,
    /// The file of a release, where it is, and after how many bytes the connection breaks.
    pub file: Vec<u8>,
    pub place: String,
    pub most: usize,
    pub asked: Vec<Question>,
}

pub struct GitHub {
    all: Arc<Mutex<Answers>>,
    pub proxy: String,
}

fn hold(all: &Mutex<Answers>) -> MutexGuard<'_, Answers> {
    all.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Makes <name>.pem and <name>.key.
pub fn certificate(home: &Path, name: &str, more: &[&str]) -> Res<()> {
    let how = ["req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "2"];
    said(Command::new("openssl").current_dir(home).args(how).args(["-keyout", &format!("{name}.key"), "-out", &format!("{name}.pem")]).args(more))?;
    Ok(())
}

impl GitHub {
    /// Whoever trusts root.pem in this folder takes it for GitHub.
    #[expect(deprecated, reason = "the app uses the same one, see updates.rs")]
    pub fn open(home: &Path) -> Res<GitHub> {
        certificate(home, "root", &["-subj", "/CN=Test root"])?;
        let names = format!("subjectAltName=DNS:api.github.com,DNS:github.com,DNS:{FILES}");
        certificate(home, "site", &["-subj", "/CN=api.github.com", "-CA", "root.pem", "-CAkey", "root.key", "-addext", &names, "-addext", "basicConstraints=critical,CA:FALSE"])?;
        let (site, key) = (CertificateDer::from_pem_file(home.join("site.pem"))?, PrivateKeyDer::from_pem_file(home.join("site.key"))?);
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let secure = Arc::new(ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions()?.with_no_client_auth().with_single_cert(vec![site], key)?);
        let door = TcpListener::bind(("127.0.0.1", 0))?;
        let proxy = format!("http://{}", door.local_addr()?);
        let all = Arc::new(Mutex::new(Answers { code: 200, body: "[]".into(), file: vec![], place: format!("https://{FILES}/x"), most: usize::MAX, asked: vec![] }));
        let own = all.clone();
        std::thread::spawn(move || {
            for client in door.incoming().flatten() {
                let _ = serve(client, &secure, &own); // an error: it didn't like the certificate
            }
        });
        Ok(GitHub { all, proxy })
    }

    pub fn answers(&self) -> MutexGuard<'_, Answers> {
        hold(&self.all)
    }

    pub fn say(&self, code: u16, body: &Value) {
        let mut all = self.answers();
        (all.code, all.body) = (code, body.to_string());
    }

    /// Which servers it was asked for since so many questions.
    pub fn asked(&self, since: usize) -> Vec<String> {
        self.answers().asked.iter().skip(since).map(|one| one.server.clone()).collect()
    }
}

fn head(stream: &mut impl Read) -> std::io::Result<String> {
    let (mut all, mut one) = (vec![], [0]);
    while !all.ends_with(b"\r\n\r\n") && stream.read(&mut one)? > 0 {
        all.push(one[0]);
    }
    Ok(String::from_utf8_lossy(&all).into_owned())
}

fn serve(mut client: TcpStream, secure: &Arc<ServerConfig>, all: &Mutex<Answers>) -> Res<()> {
    let wanted = head(&mut client)?;
    let server = wanted.strip_prefix("CONNECT ").and_then(|rest| rest.split_whitespace().next()).unwrap_or(&wanted).to_string();
    client.write_all(b"HTTP/1.1 200 OK\r\n\r\n")?;
    let mut stream = StreamOwned::new(ServerConnection::new(secure.clone())?, client);
    let question = head(&mut stream)?;
    let mut all = hold(all);
    all.asked.push(Question { server: server.clone(), head: question });
    let (code, more, body, most) = match server.as_str() {
        "api.github.com:443" => (all.code, String::new(), all.body.clone().into_bytes(), usize::MAX),
        "github.com:443" => (302, format!("Location: {}\r\n", all.place), vec![], usize::MAX),
        _ => (200, String::new(), all.file.clone(), all.most),
    };
    drop(all);
    stream.write_all(format!("HTTP/1.1 {code} X\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes())?;
    stream.write_all(&body[..most.min(body.len())])?;
    stream.flush()?;
    Ok(())
}

/// What GitHub says about a release. more: what is different about this one.
pub fn release(page: &str, tag: &str, more: Value) -> Value {
    with(json!({"tag_name": tag, "published_at": "2027-01-02T03:04:05Z", "html_url": format!("{page}/tag/{tag}"), "draft": false, "prerelease": false}), more)
}

/// The first one, with what the second one says instead.
pub fn with(mut base: Value, more: Value) -> Value {
    if let (Some(base), Value::Object(more)) = (base.as_object_mut(), more) {
        base.extend(more);
    }
    base
}
