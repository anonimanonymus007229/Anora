//! What music.youtube.com answers to the kept session (cookie names and flags only).
use auth::google::{Session, session};

fn main() {
    let Session::Cookies { cookie, .. } = session() else { println!("no cookie session"); return };
    let names: Vec<&str> = cookie.split(';').map(|kv| kv.trim().split('=').next().unwrap_or("")).collect();
    println!("cookie names ({}): {names:?}", names.len());
    let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";
    let r = ureq::get("https://music.youtube.com/").set("Cookie", &cookie).set("User-Agent", ua).set("Accept-Language", "en").call();
    match r {
        Ok(r) => {
            let status = r.status();
            let body = r.into_string().unwrap_or_default();
            println!(
                "status {status}, {} bytes, LOGGED_IN:true {}, LOGGED_IN:false {}, consent page {}",
                body.len(),
                body.contains("\"LOGGED_IN\":true"),
                body.contains("\"LOGGED_IN\":false"),
                body.contains("consent.youtube.com") || body.contains("consent.google")
            );
        }
        Err(e) => println!("error: {e}"),
    }
}
