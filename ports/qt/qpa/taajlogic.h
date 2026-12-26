// taajlogic.h - the TheTaaJ platform plugin's logic that needs no window
// (ports/qt/qpa, qt-1): what the display's events become in Qt's terms,
// and how pixels go from Qt's image into the window's. Plain C++ and
// Qt's enums alone (qnamespace.h), so that ports/qt/qpa/logic-test.cpp
// tests it on the host, with no display and no Qt library.
#ifndef TAAJLOGIC_H
#define TAAJLOGIC_H

#include <QtCore/qnamespace.h>

#include <cstddef>
#include <cstdint>
#include <string>
#include <vector>

namespace taajlogic {

// gui::protocol's modifier bits, as taaj/window.h names them
// (TAAJ_WINDOW_SHIFT, _CONTROL, _ALT) and SUPER (K233), which the
// display passes on held with other keys.
constexpr uint8_t SHIFT = 1, CONTROL = 2, ALT = 4, SUPER = 8;

// Linux's key codes the display sends (input-event-codes.h), as far as
// they are kept here: KEY_CODES and over are taken as unknown.
constexpr uint16_t KEY_CODES = 256;

// The Qt key a Linux key code names, as on a US keyboard with nothing
// held (letters as Qt::Key_A..Key_Z, digits as Key_0..Key_9), or 0 for a
// code with no Qt key (or over KEY_CODES).
int qtKey(uint16_t code);

// Whether the code is a key of the keypad (Qt::KeypadModifier).
bool keypad(uint16_t code);

// The Qt modifiers for the display's bits, plus Qt::KeypadModifier for
// a keypad key's code.
Qt::KeyboardModifiers modifiers(uint8_t bits, uint16_t code);

// What a KEY event's bytes are as a key's text: UTF-8 that a text
// field should insert - empty for bytes a terminal sends for keys that
// are not text (control characters, DEL, ESC's sequences) or that are
// not valid UTF-8.
std::string text(const uint8_t *bytes, size_t length);

// The key for a press whose text is `text`: its one character's capital
// in Latin-1 (Qt's rule: Shift+1 is Key_Exclam, Shift+A Key_A), else
// what the code names; Key_unknown if neither knows.
int keyFor(uint16_t code, const std::string &text);

// As keyFor, for a key with `mods` held: Shift+Tab is Key_Backtab, as
// Qt's widgets want it (the focus moved back).
int keyFor(uint16_t code, const std::string &text, Qt::KeyboardModifiers mods);

// One key event for Qt.
struct KeyEvent {
    bool press;
    int key;
    Qt::KeyboardModifiers modifiers;
    std::string text;
    bool autorepeat;
    uint16_t code; // Linux's, as the native scan code; 0 for text alone
};

// The display tells a key twice: KEYCODE (which key, down or up, the
// modifiers after it) and then, if it makes any, KEY (the bytes a
// terminal sends). Qt wants one press carrying its text. A KEYCODE down
// is held until the next event: KEY bytes then are its text; anything
// else (another code, a pointer event, a short time with nothing more)
// sends it with none - not the end of what is waiting alone: the KEY
// may not have been sent yet. KEY bytes with no press held - an input method's text -
// are a press and a release of Key_unknown with that text, which a text
// field inserts as it would a typed key.
class KeyAssembler {
public:
    // A KEYCODE event. Returns what Qt gets now.
    std::vector<KeyEvent> keycode(uint16_t code, bool down, uint8_t bits);
    // A KEY event's bytes.
    std::vector<KeyEvent> bytes(const uint8_t *bytes, size_t length);
    // Any other event, or the KEY bytes not come in time (the window's
    // short timer, after the end of what is waiting): the press held goes.
    std::vector<KeyEvent> flush();
    // A press is held for its KEY bytes.
    bool held() const { return held_; }
    // Focus lost: keys down are let go by the display without telling
    // this window; forget them, so the next down is not a repeat.
    void reset();

private:
    bool held_ = false;
    // Tab's press was Backtab: its release is too, if Shift went first.
    bool backtab_ = false;
    KeyEvent pending_{};
    bool down_[KEY_CODES] = {};
};

// The display's buttons (1 left, 2 right, 4 middle) as Qt's.
Qt::MouseButtons buttons(uint8_t bits);

// One mouse event for Qt: a press or release of `button`, or a move
// (button Qt::NoButton), with `state` the buttons held after it.
struct MouseEvent {
    enum Kind { Move, Press, Release } kind;
    Qt::MouseButton button;
    Qt::MouseButtons state;
};

// A POINTER event: the buttons held before and after. A move if none
// changed; else one press or release for each that did - releases
// first, then presses, left, right, middle - each with the state after
// it alone.
std::vector<MouseEvent> pointer(uint8_t before, uint8_t after);

// A WHEEL event's clicks (positive away from the user) as Qt's angle
// delta: 120 eighths of a degree a click, positive up.
int wheelAngle(int clicks);

// A rectangle, Qt's way: x, y and a size; empty if either side is 0
// or less.
struct Rect {
    int x, y, width, height;
    bool empty() const { return width <= 0 || height <= 0; }
};

// `r` cut to (0, 0, width, height).
Rect clip(Rect r, int width, int height);

// The window's pixel format (struct taaj_window_format).
struct Format {
    uint8_t red_size, red_shift, green_size, green_shift, blue_size, blue_shift;
};

// Whether Qt's QImage::Format_RGB32 pixels (0xffRRGGBB) are the
// window's as they are: 8 bits each at 16, 8 and 0 (what the display
// gives today); the other bits are not looked at by the display.
bool sameAsRgb32(const Format &format);

// A pixel 0xAARRGGBB in the window's format.
uint32_t pack(uint32_t argb, const Format &format);

// Copies `r` of `source` (Format_RGB32, `sourceStride` pixels a row,
// sourceWidth x sourceHeight) to the same place in `target` (the
// window's pixels, `targetStride` a row, targetWidth x targetHeight, in
// `format`), cut to both. Returns the part copied (empty: nothing).
Rect copy(const uint32_t *source, size_t sourceStride, int sourceWidth, int sourceHeight, uint32_t *target,
          size_t targetStride, int targetWidth, int targetHeight, const Format &format, Rect r);

// Frames paced by the display's answers (taaj_window_present and its
// TAAJ_WINDOW_SHOWN): Qt asks for an update (QWindow::requestUpdate:
// widgets do, for every repaint); with no frame on its way to the
// screen it is given at once, else when the display says the frame is
// shown - so a widget repainting fast draws once a composition, never
// over a frame not yet seen.
class FramePacer {
public:
    // Qt asks. True: deliver the update now.
    bool requested();
    // A frame was presented.
    void presented();
    // The display answered a frame (shown, throttled or discarded).
    // True: an update asked for meanwhile is due now.
    bool answered();
    // The display went away or started again: nothing is on its way.
    void reset();
    int outstanding() const { return outstanding_; }

private:
    int outstanding_ = 0;
    bool wanted_ = false;
};

// Popups and dialogs (qt-popup-2, K233, docs/design/k233-popups.md):
// what a Qt window is to the display, and how it is asked for.
enum class Popup {
    None = 0,    // an ordinary window
    Menu = 1,    // Qt::Popup: QMenu, QComboBox's list (TAAJ_POPUP_MENU)
    Tooltip = 2, // Qt::ToolTip: QToolTip (TAAJ_POPUP_TOOLTIP)
    Dialog = 3,  // Qt::Dialog or Qt::Sheet with a parent (TAAJ_POPUP_DIALOG)
};

// What a window of `flags` is; `parented`: it has a transient parent.
// A dialog with none is an ordinary window; a menu or tool tip is one
// whatever its parent (one is found for it, or it is not shown).
Popup popupOf(Qt::WindowFlags flags, bool parented);

// A menu or tool tip asked for: TAAJ_POPUP_BELOW (0) or _RIGHT (1), and
// the anchor, in the parent's pixels from its top-left: (x, y), `width`
// wide (0: a point).
struct PopupAsk {
    int edge;
    int x;
    int y;
    int width;
};

// Qt put the popup's top-left at (`x`, `y`) of its parent, which is
// `width` x `height`; `submenu`: a menu of a menu. Clipped into the parent
// (the display refuses an anchor outside it; Qt's tool tips go below the
// pointer, past the window's foot near it):
//   - a submenu: RIGHT of a line from the parent's left edge to Qt's x -
//     Qt's place, and flipped by the display it goes left of the whole
//     parent menu, not over it; Qt's own flip (x at or left of 0) taken
//     as the parent's width, so the display chooses the side;
//   - else BELOW the point - a menu flipped by the display goes above it.
PopupAsk popupAsk(int x, int y, int width, int height, bool submenu);

// A menu whose transient parent is a window, not a menu, may still be a
// submenu (qt-popup-2's review): QMenu takes its native parent widget's
// window as the transient parent, so `new QMenu(title, mainWindow)` added
// to a menu has the main window. Its parent menu is found by place:
// Qt put a submenu beside its menu's item - its left at the menu's right
// edge, or its right at the menu's left edge (flipped), a few pixels
// either way, its top within the menu's height. `menus`: the open menus,
// top first; `popup`: where Qt put the new one. The first that fits, or
// -1: not a submenu (a menu bar's next menu, a combo box's list).
int submenuOf(const std::vector<Rect> &menus, Rect popup);

// The same over Qt's popup list, `open` bottom first as Qt keeps it,
// without the window asking; `self`: how many of `open` were below it in
// Qt's list (-1: not listed yet, as a popup being shown for the first
// time): only the popups below it count - never one
// opened from it, such as its own submenu when it is opened again (a
// move or resize: qt-popup-2's third review). The index in `open`, or -1.
int submenuAmong(const std::vector<Rect> &open, int self, Rect popup);

// The attempts to open a window, numbered (qt-popup-2's review): a
// refusal's close, queued for later, is for its own attempt only - not
// for the same window shown again and opened since.
class Attempts {
public:
    unsigned next() { return ++count_; }
    bool current(unsigned attempt) const { return attempt == count_; }

private:
    unsigned count_ = 0;
};

} // namespace taajlogic

#endif
