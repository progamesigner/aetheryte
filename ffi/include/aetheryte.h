#ifndef AETHERYTE_H
#define AETHERYTE_H

#ifdef __cplusplus
extern "C" {
#endif

typedef struct AetheryteHandle AetheryteHandle;

/* event_json is borrowed and only valid during the call. */
typedef void (*AetheryteEventFn)(const char *event_json, void *context);

AetheryteHandle *aetheryte_create(void);
void aetheryte_destroy(AetheryteHandle *handle);

/* The full version, prerelease included, e.g. "0.3.0-rc.1"; static, never freed. */
const char *aetheryte_version(void);

/* Caller must release every returned string with aetheryte_free_string. */
char *aetheryte_state_json(AetheryteHandle *handle);
char *aetheryte_dispatch_json(AetheryteHandle *handle, const char *intent_json);
char *aetheryte_login_json(const char *request_json);
char *aetheryte_prepare_launch_json(const char *request_json);
char *aetheryte_launch_game_json(const char *request_json);

/* The calls below block; run them off the UI thread. */
char *aetheryte_wine_status_json(const char *request_json);
char *aetheryte_wine_install_json(const char *request_json, AetheryteEventFn on_progress, void *context);
char *aetheryte_wine_open_winecfg_json(const char *request_json);
char *aetheryte_wine_rebuild_prefix_json(const char *request_json);
char *aetheryte_run_game_json(const char *request_json, AetheryteEventFn on_event, void *context);
/* Sync replies are {"ok":true,"result":{"outcome":...}} or {"ok":false,"error":...}. */
/* Conflict files include a localized change message as a {"key","args"?} object. */
char *aetheryte_sync_pull_json(const char *request_json);
char *aetheryte_sync_push_json(const char *request_json);
/* Echo the conflict revision with choices. A changed revision can return a new conflict. */
char *aetheryte_sync_resolve_json(const char *request_json);
/* {"region"?} -> {"ok":true,"result":path|null}: the folder to suggest for a new install. */
char *aetheryte_default_game_dir_json(const char *request_json);
/* {"region"?,"home","data"} -> {"ok":true,"result":{"profiles","default_user_dir","sync_state"}}. */
/* Moves Taiwan's pre-0.4.0 folders into the region's first. */
char *aetheryte_region_layout_json(const char *request_json);
/* {"op":"get|set|delete","account","kind":"password|totp","value"?} -> {"ok":true,"result":secret|null} */
/* The kinds "sealed_password" and "sealed_totp" hold what the app encrypted itself. */
/* {"op":"code","account"} | {"op":"preview","value"} -> {"ok":true,"result":{"code","expiresAt"}|null} */
/* or {"ok":false,"error","kind":"unavailable|failed|invalid"}; may block while the system asks to unlock. */
char *aetheryte_secret_json(const char *request_json);
/* Requests are {"game_dir","region"?,"install_game"?}; install_game permits a full install. */
/* Check replies {"ok":true,"result":{"state":"installed|empty|installing","needs_patch",...}}. */
/* Install replies {"ok":true}; its progress events carry "stage": checking|downloading|applying. */
char *aetheryte_patch_check_json(const char *request_json);
char *aetheryte_patch_install_json(const char *request_json, AetheryteEventFn on_progress, void *context);
/* Feeds take {"region"?} and reply {"ok":true,"result":...} or {"ok":false,"error":...}. */
/* worlds: [{"name","status","can_create"}]; status 0 maintenance, 1 normal, 2 special, 3 preferred, 4 congested. */
char *aetheryte_worlds_json(const char *request_json);
/* news: {"banners":[{"image","link"}],"items":[{"title","date","category":"event|update|maint|other","link","pinned"}]}. */
char *aetheryte_news_json(const char *request_json);
/* region links: {"member","store","upgrade","news"}, or a null result for unsupported regions; no network. */
char *aetheryte_region_links_json(const char *request_json);
/* {"saved":"<tag>"|null,"system":"zh-Hant-TW","platform":"mac|win|linux"} gives {"language","texts":{key: text},
   "languages":[{"tag","name"}]}: the interface's words, with {name} where a value goes; no network.
   Every "error" is either a string to show as it is or {"key","args":{name: error}} for these texts. */
char *aetheryte_texts_json(const char *request_json);
/* themes, the default first: [{"id","group":"general|game|festival","name","description" (text keys),"scheme":"light|dark"|null,
   "surfaces":{"window","card","field","line","frame","frame_width","text","secondary","ok"}|null,"light":accent|null,
   "dark":accent|null,"art":{"motif","scene"}|null,"swatch":["#RRGGBB"]}]; accent is {"accent","on_accent","link"}. */
char *aetheryte_themes_json(void);
/* A festival's motifs around the main window, the large one first: {"width","height","title_height",
   "title_taken":[[left,right]],"banner":rect,"news":rect,"login":rect} gives [{"x","y" (the centre),"size",
   "turn" (degrees),"line","opacity","card_opacity"}]; rect is {"x","y","w","h"}, all in logical pixels. */
char *aetheryte_theme_spots_json(const char *request_json);
/* Update check takes {"current"?,"file"?} and replies {"ok":true,"result":null|{"version","notes_url",
   "notes":{"zh-TW":[...]},"file":null|{"urls","size","sha256"}}}; it fails while no signing key is set. */
char *aetheryte_update_check_json(const char *request_json);
/* Update download takes {"file":{...},"dest"}; progress events are {"downloaded","total"}. */
char *aetheryte_update_download_json(const char *request_json, AetheryteEventFn on_progress, void *context);
void aetheryte_free_string(char *ptr);

#ifdef __cplusplus
}
#endif

#endif
