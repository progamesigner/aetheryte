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

/* Caller must release every returned string with aetheryte_free_string. */
char *aetheryte_state_json(AetheryteHandle *handle);
char *aetheryte_dispatch_json(AetheryteHandle *handle, const char *intent_json);
char *aetheryte_login_json(const char *request_json);
char *aetheryte_prepare_launch_json(const char *request_json);
char *aetheryte_launch_game_json(const char *request_json);

/* The calls below block; run them off the UI thread. */
char *aetheryte_wine_status_json(const char *request_json);
char *aetheryte_wine_install_json(const char *request_json, AetheryteEventFn on_progress, void *context);
char *aetheryte_run_game_json(const char *request_json, AetheryteEventFn on_event, void *context);
/* Sync replies are {"ok":true,"result":{"outcome":...}} or {"ok":false,"error":...}. */
char *aetheryte_sync_pull_json(const char *request_json);
char *aetheryte_sync_push_json(const char *request_json);
char *aetheryte_sync_resolve_json(const char *request_json);
/* {"region"?} -> {"ok":true,"result":path|null}: the folder to suggest for a new install. */
char *aetheryte_default_game_dir_json(const char *request_json);
/* Requests are {"game_dir","region"?,"install_game"?}; install_game permits a full install. */
/* Check replies {"ok":true,"result":{"state":"installed|empty|installing","needs_patch",...}}. */
/* Install replies {"ok":true}; its progress events carry "stage": checking|downloading|applying. */
char *aetheryte_patch_check_json(const char *request_json);
char *aetheryte_patch_install_json(const char *request_json, AetheryteEventFn on_progress, void *context);
void aetheryte_free_string(char *ptr);

#ifdef __cplusplus
}
#endif

#endif
