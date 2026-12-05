//! Écoute des chaînes pendant quelques secondes et compte ce qui arrive :
//! `cargo run -p obs-chat --example ecoute -- twitch:chaine1 twitch:chaine2`.

use obs_chat::{Channel, Hub, Item, Platform};
use std::collections::HashMap;
use std::time::{Duration, Instant};

fn main() {
    let secs: u64 = std::env::var("DUREE").ok().and_then(|v| v.parse().ok()).unwrap_or(20);
    let channels: Vec<Channel> = std::env::args()
        .skip(1)
        .filter_map(|a| {
            let (p, n) = a.split_once(':')?;
            let platform = match p {
                "twitch" => Platform::Twitch,
                "kick" => Platform::Kick,
                _ => return None,
            };
            Some(Channel { platform, name: n.to_owned() })
        })
        .collect();
    let mut hub = Hub::default();
    hub.set_channels(&channels);
    let mut messages: HashMap<String, usize> = HashMap::new();
    let mut events = 0;
    let mut samples = Vec::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(secs) {
        for item in hub.drain() {
            match item {
                Item::Message(m) => {
                    *messages.entry(m.channel.clone()).or_default() += 1;
                    if samples.len() < 4 {
                        let t: String = m.text().chars().take(40).collect();
                        samples.push(format!(
                            "[{}] {} ({} badges, {} morceaux) : {t}",
                            m.channel,
                            m.user,
                            m.badges.len(),
                            m.parts.len()
                        ));
                    }
                }
                Item::Event(e) => {
                    events += 1;
                    println!("événement [{}] {} {:?}", e.channel, e.user, e.kind);
                }
                Item::Status { channel, status, .. } => println!("état [{channel}] {status:?}"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for s in samples {
        println!("{s}");
    }
    println!("messages par chaîne : {messages:?} ; événements : {events}");
}
