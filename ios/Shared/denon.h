#ifndef DENON_H
#define DENON_H
#include <stdint.h>

/// Connects to the speaker, runs one command, and returns the state after it as JSON, or {"error": "..."}.
/// Blocks for up to about 15 seconds. Free the reply with denon_free.
/// command: "", "power:on|off", "mute:on|off", "volume:0-100", "input:<id>", "station:<id>",
/// "find:<text>", "add:<id>\t<name>", "remove:<id>"
/// or "cd:play|pause|next|previous" (also for the radio and AirPlay).
char *_Nonnull denon_run(const char *_Nullable address, uint8_t limit, const char *_Nullable command);
void denon_free(char *_Nullable reply);

#endif
