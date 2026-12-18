/* Mirror a log line to the unified log, readable with
 *   log show --predicate 'subsystem == "com.kay-dutch.alienaquarium"'
 * The text is marked public so it is not redacted to <private>.
 * From matrixdreams-scr (same author, MIT). */
#include <os/log.h>

static os_log_t alien_aquarium_log;

void alien_aquarium_os_log(const char *message) {
    if (alien_aquarium_log == NULL) {
        alien_aquarium_log = os_log_create("com.kay-dutch.alienaquarium", "saver");
    }
    os_log_with_type(alien_aquarium_log, OS_LOG_TYPE_DEFAULT, "%{public}s", message);
}
