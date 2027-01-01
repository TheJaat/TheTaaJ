// taajlogic.cpp - see taajlogic.h.
#include "taajlogic.h"

#include <cstring>

namespace taajlogic {

namespace {

// Linux's key codes (input-event-codes.h) and the Qt keys they name.
struct Name {
    uint16_t code;
    int key;
};

constexpr Name NAMES[] = {
    {1, Qt::Key_Escape},
    {2, Qt::Key_1}, {3, Qt::Key_2}, {4, Qt::Key_3}, {5, Qt::Key_4}, {6, Qt::Key_5},
    {7, Qt::Key_6}, {8, Qt::Key_7}, {9, Qt::Key_8}, {10, Qt::Key_9}, {11, Qt::Key_0},
    {12, Qt::Key_Minus}, {13, Qt::Key_Equal}, {14, Qt::Key_Backspace}, {15, Qt::Key_Tab},
    {16, Qt::Key_Q}, {17, Qt::Key_W}, {18, Qt::Key_E}, {19, Qt::Key_R}, {20, Qt::Key_T},
    {21, Qt::Key_Y}, {22, Qt::Key_U}, {23, Qt::Key_I}, {24, Qt::Key_O}, {25, Qt::Key_P},
    {26, Qt::Key_BracketLeft}, {27, Qt::Key_BracketRight}, {28, Qt::Key_Return}, {29, Qt::Key_Control},
    {30, Qt::Key_A}, {31, Qt::Key_S}, {32, Qt::Key_D}, {33, Qt::Key_F}, {34, Qt::Key_G},
    {35, Qt::Key_H}, {36, Qt::Key_J}, {37, Qt::Key_K}, {38, Qt::Key_L}, {39, Qt::Key_Semicolon},
    {40, Qt::Key_Apostrophe}, {41, Qt::Key_QuoteLeft}, {42, Qt::Key_Shift}, {43, Qt::Key_Backslash},
    {44, Qt::Key_Z}, {45, Qt::Key_X}, {46, Qt::Key_C}, {47, Qt::Key_V}, {48, Qt::Key_B},
    {49, Qt::Key_N}, {50, Qt::Key_M}, {51, Qt::Key_Comma}, {52, Qt::Key_Period}, {53, Qt::Key_Slash},
    {54, Qt::Key_Shift}, {55, Qt::Key_Asterisk}, {56, Qt::Key_Alt}, {57, Qt::Key_Space},
    {58, Qt::Key_CapsLock},
    {59, Qt::Key_F1}, {60, Qt::Key_F2}, {61, Qt::Key_F3}, {62, Qt::Key_F4}, {63, Qt::Key_F5},
    {64, Qt::Key_F6}, {65, Qt::Key_F7}, {66, Qt::Key_F8}, {67, Qt::Key_F9}, {68, Qt::Key_F10},
    {69, Qt::Key_NumLock}, {70, Qt::Key_ScrollLock},
    {71, Qt::Key_7}, {72, Qt::Key_8}, {73, Qt::Key_9}, {74, Qt::Key_Minus},
    {75, Qt::Key_4}, {76, Qt::Key_5}, {77, Qt::Key_6}, {78, Qt::Key_Plus},
    {79, Qt::Key_1}, {80, Qt::Key_2}, {81, Qt::Key_3}, {82, Qt::Key_0}, {83, Qt::Key_Period},
    {86, Qt::Key_Less}, {87, Qt::Key_F11}, {88, Qt::Key_F12},
    {96, Qt::Key_Enter}, {97, Qt::Key_Control}, {98, Qt::Key_Slash}, {99, Qt::Key_Print},
    {100, Qt::Key_Alt}, {102, Qt::Key_Home}, {103, Qt::Key_Up}, {104, Qt::Key_PageUp},
    {105, Qt::Key_Left}, {106, Qt::Key_Right}, {107, Qt::Key_End}, {108, Qt::Key_Down},
    {109, Qt::Key_PageDown}, {110, Qt::Key_Insert}, {111, Qt::Key_Delete},
    {113, Qt::Key_VolumeMute}, {114, Qt::Key_VolumeDown}, {115, Qt::Key_VolumeUp},
    {119, Qt::Key_Pause}, {125, Qt::Key_Meta}, {126, Qt::Key_Meta}, {127, Qt::Key_Menu},
};

bool validUtf8(const uint8_t *bytes, size_t length)
{
    size_t i = 0;
    while (i < length) {
        uint8_t b = bytes[i];
        size_t more;
        uint32_t c;
        if (b < 0x80) {
            i++;
            continue;
        } else if ((b & 0xe0) == 0xc0) {
            more = 1;
            c = b & 0x1f;
        } else if ((b & 0xf0) == 0xe0) {
            more = 2;
            c = b & 0x0f;
        } else if ((b & 0xf8) == 0xf0) {
            more = 3;
            c = b & 0x07;
        } else {
            return false;
        }
        // Its last byte, bytes[i + more], must be there.
        if (i + more >= length)
            return false;
        for (size_t k = 1; k <= more; k++) {
            if ((bytes[i + k] & 0xc0) != 0x80)
                return false;
            c = c << 6 | (bytes[i + k] & 0x3f);
        }
        // Overlong forms, surrogates and past U+10FFFF are not UTF-8.
        static const uint32_t least[] = {0, 0x80, 0x800, 0x10000};
        if (c < least[more] || (c >= 0xd800 && c <= 0xdfff) || c > 0x10ffff)
            return false;
        i += 1 + more;
    }
    return true;
}

} // namespace

int qtKey(uint16_t code)
{
    for (const Name &name : NAMES) {
        if (name.code == code)
            return name.key;
    }
    return 0;
}

bool keypad(uint16_t code)
{
    return (code >= 71 && code <= 83) || code == 55 || code == 96 || code == 98;
}

Qt::KeyboardModifiers modifiers(uint8_t bits, uint16_t code)
{
    Qt::KeyboardModifiers result = Qt::NoModifier;
    if (bits & SHIFT)
        result |= Qt::ShiftModifier;
    if (bits & CONTROL)
        result |= Qt::ControlModifier;
    if (bits & ALT)
        result |= Qt::AltModifier;
    if (bits & SUPER)
        result |= Qt::MetaModifier;
    if (keypad(code))
        result |= Qt::KeypadModifier;
    return result;
}

std::string text(const uint8_t *bytes, size_t length)
{
    if (length == 0 || !validUtf8(bytes, length))
        return std::string();
    for (size_t i = 0; i < length; i++) {
        if (bytes[i] < 0x20 || bytes[i] == 0x7f)
            return std::string();
    }
    return std::string(reinterpret_cast<const char *>(bytes), length);
}

int keyFor(uint16_t code, const std::string &text)
{
    if (text.size() == 1) {
        unsigned char c = static_cast<unsigned char>(text[0]);
        if (c >= 'a' && c <= 'z')
            c = c - 'a' + 'A';
        return c;
    }
    // Two bytes of UTF-8 for one character of Latin-1 (U+0080-U+00FF).
    if (text.size() == 2 && (static_cast<unsigned char>(text[0]) & 0xfe) == 0xc2) {
        unsigned c = (static_cast<unsigned char>(text[0]) & 0x1f) << 6 | (static_cast<unsigned char>(text[1]) & 0x3f);
        // Latin-1's small letters to capitals, as Qt's keys are: à-þ
        // (but ÷) to À-Þ.
        if (c >= 0xe0 && c <= 0xfe && c != 0xf7)
            c -= 0x20;
        return static_cast<int>(c);
    }
    int key = qtKey(code);
    return key ? key : static_cast<int>(Qt::Key_unknown);
}

int keyFor(uint16_t code, const std::string &text, Qt::KeyboardModifiers mods)
{
    int key = keyFor(code, text);
    if (key == Qt::Key_Tab && (mods & Qt::ShiftModifier))
        return Qt::Key_Backtab;
    return key;
}

std::vector<KeyEvent> KeyAssembler::keycode(uint16_t code, bool down, uint8_t bits)
{
    std::vector<KeyEvent> out = flush();
    bool known = code < KEY_CODES;
    if (down) {
        bool repeat = known && down_[code];
        if (known)
            down_[code] = true;
        held_ = true;
        pending_ = KeyEvent{true, 0, modifiers(bits, code), std::string(), repeat, code};
    } else {
        // An up whose down this window never heard (the focus came with
        // the key held) is still told: Qt ignores a release it did not
        // see pressed.
        if (known)
            down_[code] = false;
        const Qt::KeyboardModifiers mods = modifiers(bits, code);
        int key = keyFor(code, std::string(), mods);
        if (key == Qt::Key_Tab && backtab_)
            key = Qt::Key_Backtab;
        if (key == Qt::Key_Tab || key == Qt::Key_Backtab)
            backtab_ = false;
        out.push_back(KeyEvent{false, key, mods, std::string(), false, code});
    }
    return out;
}

std::vector<KeyEvent> KeyAssembler::bytes(const uint8_t *bytes, size_t length)
{
    std::vector<KeyEvent> out;
    std::string t = text(bytes, length);
    if (held_) {
        held_ = false;
        pending_.text = t;
        pending_.key = keyFor(pending_.code, t, pending_.modifiers);
        if (pending_.key == Qt::Key_Backtab || pending_.key == Qt::Key_Tab)
            backtab_ = pending_.key == Qt::Key_Backtab;
        out.push_back(pending_);
        return out;
    }
    if (t.empty())
        return out;
    out.push_back(KeyEvent{true, Qt::Key_unknown, Qt::NoModifier, t, false, 0});
    out.push_back(KeyEvent{false, Qt::Key_unknown, Qt::NoModifier, t, false, 0});
    return out;
}

std::vector<KeyEvent> KeyAssembler::flush()
{
    std::vector<KeyEvent> out;
    if (held_) {
        held_ = false;
        pending_.key = keyFor(pending_.code, std::string(), pending_.modifiers);
        if (pending_.key == Qt::Key_Backtab || pending_.key == Qt::Key_Tab)
            backtab_ = pending_.key == Qt::Key_Backtab;
        out.push_back(pending_);
    }
    return out;
}

void KeyAssembler::reset()
{
    held_ = false;
    backtab_ = false;
    std::memset(down_, 0, sizeof down_);
}

Qt::MouseButtons buttons(uint8_t bits)
{
    Qt::MouseButtons result = Qt::NoButton;
    if (bits & 1)
        result |= Qt::LeftButton;
    if (bits & 2)
        result |= Qt::RightButton;
    if (bits & 4)
        result |= Qt::MiddleButton;
    return result;
}

std::vector<MouseEvent> pointer(uint8_t before, uint8_t after)
{
    static const struct {
        uint8_t bit;
        Qt::MouseButton button;
    } order[] = {{1, Qt::LeftButton}, {2, Qt::RightButton}, {4, Qt::MiddleButton}};
    std::vector<MouseEvent> out;
    uint8_t state = before & 7;
    after &= 7;
    if (state == after) {
        out.push_back(MouseEvent{MouseEvent::Move, Qt::NoButton, buttons(after)});
        return out;
    }
    for (const auto &b : order) {
        if ((state & b.bit) && !(after & b.bit)) {
            state &= ~b.bit;
            out.push_back(MouseEvent{MouseEvent::Release, b.button, buttons(state)});
        }
    }
    for (const auto &b : order) {
        if (!(state & b.bit) && (after & b.bit)) {
            state |= b.bit;
            out.push_back(MouseEvent{MouseEvent::Press, b.button, buttons(state)});
        }
    }
    return out;
}

int wheelAngle(int clicks)
{
    return clicks * 120;
}

Rect clip(Rect r, int width, int height)
{
    if (r.empty() || width <= 0 || height <= 0)
        return Rect{0, 0, 0, 0};
    // In 64 bits: x + width may pass INT_MAX.
    long long x0 = r.x < 0 ? 0 : r.x;
    long long y0 = r.y < 0 ? 0 : r.y;
    long long x1 = static_cast<long long>(r.x) + r.width;
    long long y1 = static_cast<long long>(r.y) + r.height;
    if (x1 > width)
        x1 = width;
    if (y1 > height)
        y1 = height;
    if (x1 <= x0 || y1 <= y0)
        return Rect{0, 0, 0, 0};
    return Rect{static_cast<int>(x0), static_cast<int>(y0), static_cast<int>(x1 - x0), static_cast<int>(y1 - y0)};
}

bool sameAsRgb32(const Format &f)
{
    return f.red_size == 8 && f.red_shift == 16 && f.green_size == 8 && f.green_shift == 8 && f.blue_size == 8
        && f.blue_shift == 0;
}

uint32_t pack(uint32_t argb, const Format &f)
{
    auto part = [](uint32_t value, uint8_t size, uint8_t shift) -> uint32_t {
        if (size == 0 || size > 8 || shift >= 32)
            return 0;
        return (value >> (8 - size)) << shift;
    };
    return part(argb >> 16 & 0xff, f.red_size, f.red_shift) | part(argb >> 8 & 0xff, f.green_size, f.green_shift)
        | part(argb & 0xff, f.blue_size, f.blue_shift);
}

Rect copy(const uint32_t *source, size_t sourceStride, int sourceWidth, int sourceHeight, uint32_t *target,
          size_t targetStride, int targetWidth, int targetHeight, const Format &format, Rect r)
{
    if (!source || !target)
        return Rect{0, 0, 0, 0};
    r = clip(r, sourceWidth, sourceHeight);
    r = clip(r, targetWidth, targetHeight);
    if (r.empty())
        return r;
    bool same = sameAsRgb32(format);
    for (int y = r.y; y < r.y + r.height; y++) {
        const uint32_t *from = source + static_cast<size_t>(y) * sourceStride + r.x;
        uint32_t *to = target + static_cast<size_t>(y) * targetStride + r.x;
        if (same) {
            std::memcpy(to, from, static_cast<size_t>(r.width) * sizeof(uint32_t));
        } else {
            for (int x = 0; x < r.width; x++)
                to[x] = pack(from[x], format);
        }
    }
    return r;
}

bool FramePacer::requested()
{
    if (outstanding_ == 0)
        return true;
    wanted_ = true;
    return false;
}

void FramePacer::presented()
{
    outstanding_++;
}

bool FramePacer::answered()
{
    if (outstanding_ > 0)
        outstanding_--;
    if (outstanding_ == 0 && wanted_) {
        wanted_ = false;
        return true;
    }
    return false;
}

void FramePacer::reset()
{
    outstanding_ = 0;
}

Popup popupOf(Qt::WindowFlags flags, bool parented)
{
    // ToolTip's bits hold Popup's: the type compared whole.
    switch (flags & Qt::WindowType_Mask) {
    case Qt::ToolTip:
        return Popup::Tooltip;
    case Qt::Popup:
        return Popup::Menu;
    case Qt::Dialog:
    case Qt::Sheet:
        return parented ? Popup::Dialog : Popup::None;
    default:
        return Popup::None;
    }
}

int submenuOf(const std::vector<Rect> &menus, Rect popup)
{
    // Fusion overlaps a submenu with its menu by a few pixels; a little
    // more either way still counts as beside it.
    const int slack = 12;
    for (size_t i = 0; i < menus.size(); i++) {
        const Rect &m = menus[i];
        const int right = m.x + m.width;
        const bool beside = (popup.x >= right - slack && popup.x <= right + slack)
                            || (popup.x + popup.width >= m.x - slack && popup.x + popup.width <= m.x + slack);
        const bool level = popup.y >= m.y - slack && popup.y < m.y + m.height;
        if (beside && level)
            return int(i);
    }
    return -1;
}

int submenuAmong(const std::vector<Rect> &open, int self, Rect popup)
{
    const size_t end = self < 0 ? open.size() : size_t(self) < open.size() ? size_t(self) : open.size();
    std::vector<Rect> below(open.rbegin() + std::ptrdiff_t(open.size() - end), open.rend());
    const int at = submenuOf(below, popup);
    return at < 0 ? -1 : int(end) - 1 - at;
}

PopupAsk popupAsk(int x, int y, int width, int height, bool submenu)
{
    const int cx = x < 0 ? 0 : (x > width ? width : x);
    const int cy = y < 0 ? 0 : (y > height ? height : y);
    if (submenu)
        return PopupAsk{1, 0, cy, cx > 0 ? cx : width};
    return PopupAsk{0, cx, cy, 0};
}

} // namespace taajlogic
