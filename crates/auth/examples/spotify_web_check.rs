//! Checks the browser-session Spotify path end to end; prints only counts.
fn main() {
    println!("signed in: {}", auth::spotify_web::signed_in());
    match auth::spotify_web::gql("profileAttributes", serde_json::json!({})) {
        Ok(v) => println!("profile: {}", v.pointer("/data/me/profile").is_some()),
        Err(e) => println!("profile error: {e:#}"),
    }
    let vars = serde_json::json!({"filters": ["Playlists"], "order": null, "textFilter": "", "features": ["LIKED_SONGS"], "limit": 50, "offset": 0, "flatten": true, "expandedFolders": [], "folderUri": null, "includeFoldersWhenFlattening": false});
    match auth::spotify_web::gql("libraryV3", vars) {
        Ok(v) => println!("library items: {}", v.pointer("/data/me/libraryV3/items").and_then(|i| i.as_array()).map(|a| a.len()).unwrap_or(0)),
        Err(e) => println!("library error: {e:#}"),
    }
}
