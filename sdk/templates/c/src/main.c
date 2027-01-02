/* @NAME@ - made by `taaj-sdk new --c`: a window with a line of text and a
 * button, on libtaajui (taaj/ui.h). A click counts; closing the window
 * ends it. */
#include <stdio.h>
#include <syslog.h>
#include <taaj/ui.h>

/* A line in TheTaaJ's log, "[@NAME@] ...": what `taaj-sdk run` shows.
 * (Standard output goes to the terminal that started the program.) */
static void log_line(const char *text) {
    syslog(LOG_INFO, "%s", text);
}

static int count;

static void clicked(taaj_ui_widget *button, const struct taaj_ui_event *event, void *label) {
    (void)button;
    (void)event;
    char text[64];
    snprintf(text, sizeof text, "Pressed %d times.", ++count);
    taaj_ui_label_set_text(label, text);
    log_line(text);
}

int main(void) {
    taaj_ui_app *app = taaj_ui_app_new("@NAME@");
    taaj_ui_widget *window = taaj_ui_window_new(app, "@NAME@", 320, 140);
    if (window == NULL) { /* a serial terminal: no display */
        fprintf(stderr, "@NAME@: %s\n", taaj_ui_strerror(taaj_ui_last_error()));
        return 1;
    }
    taaj_ui_widget *box = taaj_ui_box_new(app, 1, 12, 16); /* vertical, gaps 12, margin 16 */
    taaj_ui_widget *label = taaj_ui_label_new(app, "Hello from @NAME@!");
    taaj_ui_widget *button = taaj_ui_button_new(app, "Count");
    taaj_ui_box_add(box, label, 1);
    taaj_ui_box_add(box, button, 0);
    taaj_ui_window_set_child(window, box);
    taaj_ui_signal_connect(button, TAAJ_UI_SIGNAL_CLICKED, clicked, label);
    log_line("window open");
    int result = taaj_ui_app_run(app); /* until the window is closed */
    log_line("closed");
    taaj_ui_app_destroy(app);
    return result == 0 ? 0 : 1;
}
