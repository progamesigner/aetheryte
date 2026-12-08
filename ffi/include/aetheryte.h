#ifndef AETHERYTE_H
#define AETHERYTE_H

#ifdef __cplusplus
extern "C" {
#endif

typedef struct AetheryteHandle AetheryteHandle;

AetheryteHandle *aetheryte_create(void);
void aetheryte_destroy(AetheryteHandle *handle);

/* Caller must release every returned string with aetheryte_free_string. */
char *aetheryte_state_json(AetheryteHandle *handle);
char *aetheryte_dispatch_json(AetheryteHandle *handle, const char *intent_json);
char *aetheryte_login_json(const char *request_json);
char *aetheryte_prepare_launch_json(const char *request_json);
char *aetheryte_launch_game_json(const char *request_json);
void aetheryte_free_string(char *ptr);

#ifdef __cplusplus
}
#endif

#endif
