//! Emotes tierces : 7TV, BetterTTV et FrankerFaceZ, que les chats de
//! Twitch affichent comme les emotes officielles. Leurs listes sont
//! publiques (API ouvertes aux clients de chat, sans compte) : les emotes
//! globales, puis celles de la chaîne, trouvées par son numéro Twitch
//! (`room-id`).

use serde_json::Value;

/// Code de l'emote et adresse de son image.
pub type EmoteSet = Vec<(String, String)>;

const AGENT: &str = "obs-rs-studio";

fn get(url: &str) -> Option<Value> {
    let mut resp = ureq::get(url).header("User-Agent", AGENT).call().ok()?;
    let body = resp.body_mut().with_config().limit(16 << 20).read_to_string().ok()?;
    serde_json::from_str(&body).ok()
}

/// Un jeu d'emotes 7TV (`{"emotes":[{"name", "data":{"host":{"url"}}}]}`).
pub fn seventv(set: &Value) -> EmoteSet {
    set["emotes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let name = e["name"].as_str()?;
            let host = e["data"]["host"]["url"].as_str()?;
            let base = if host.starts_with("//") { format!("https:{host}") } else { host.to_owned() };
            Some((name.to_owned(), format!("{base}/2x.webp")))
        })
        .collect()
}

/// Une liste d'emotes BetterTTV (`[{"id", "code"}]`).
pub fn bttv(list: &Value) -> EmoteSet {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let id = e["id"].as_str()?;
            let code = e["code"].as_str()?;
            Some((code.to_owned(), format!("https://cdn.betterttv.net/emote/{id}/2x")))
        })
        .collect()
}

/// Les jeux FrankerFaceZ (`{"sets":{"id":{"emoticons":[{"name","urls"}]}}}`).
pub fn ffz(v: &Value) -> EmoteSet {
    v["sets"]
        .as_object()
        .into_iter()
        .flat_map(|sets| sets.values())
        .flat_map(|s| s["emoticons"].as_array().into_iter().flatten())
        .filter_map(|e| {
            let name = e["name"].as_str()?;
            let urls = &e["urls"];
            let url = urls["2"].as_str().or_else(|| urls["1"].as_str())?;
            let url = if url.starts_with("//") { format!("https:{url}") } else { url.to_owned() };
            Some((name.to_owned(), url))
        })
        .collect()
}

/// Emotes globales des trois services (7TV en dernier : il l'emporte sur un
/// même code, comme dans les extensions de chat).
pub fn global() -> EmoteSet {
    let mut out = EmoteSet::new();
    if let Some(v) = get("https://api.frankerfacez.com/v1/set/global") {
        out.extend(ffz(&v));
    }
    if let Some(v) = get("https://api.betterttv.net/3/cached/emotes/global") {
        out.extend(bttv(&v));
    }
    if let Some(v) = get("https://7tv.io/v3/emote-sets/global") {
        out.extend(seventv(&v));
    }
    out
}

/// Emotes propres à une chaîne Twitch, par son numéro.
pub fn twitch_channel(room_id: &str) -> EmoteSet {
    let mut out = EmoteSet::new();
    if !room_id.bytes().all(|b| b.is_ascii_digit()) || room_id.is_empty() {
        return out;
    }
    if let Some(v) = get(&format!("https://api.frankerfacez.com/v1/room/id/{room_id}")) {
        out.extend(ffz(&v));
    }
    if let Some(v) = get(&format!("https://api.betterttv.net/3/cached/users/twitch/{room_id}")) {
        out.extend(bttv(&v["channelEmotes"]));
        out.extend(bttv(&v["sharedEmotes"]));
    }
    if let Some(v) = get(&format!("https://7tv.io/v3/users/twitch/{room_id}")) {
        out.extend(seventv(&v["emote_set"]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn listes_des_trois_services() {
        let s = seventv(&json!({ "emotes": [
            { "name": "GIGACHAD", "data": { "host": { "url": "//cdn.7tv.app/emote/01ABC" } } },
            { "name": "sans-hote", "data": {} }
        ]}));
        assert_eq!(s, vec![("GIGACHAD".to_owned(), "https://cdn.7tv.app/emote/01ABC/2x.webp".to_owned())]);
        let b = bttv(&json!([{ "id": "54fa925e01e468494b85b54d", "code": "OhMyGoodness" }]));
        assert_eq!(b[0].1, "https://cdn.betterttv.net/emote/54fa925e01e468494b85b54d/2x");
        let f = ffz(&json!({ "sets": { "3": { "emoticons": [
            { "name": "LilZ", "urls": { "1": "https://cdn.frankerfacez.com/emote/28136/1", "2": "https://cdn.frankerfacez.com/emote/28136/2" } }
        ]}}}));
        assert_eq!(f, vec![("LilZ".to_owned(), "https://cdn.frankerfacez.com/emote/28136/2".to_owned())]);
        assert!(twitch_channel("12; rm").is_empty());
    }
}
