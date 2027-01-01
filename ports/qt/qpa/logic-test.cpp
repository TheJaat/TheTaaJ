// logic-test.cpp - the TheTaaJ platform plugin's logic (taajlogic.cpp),
// tested on the host: `make qt-qpa-host-test`. No display, no Qt
// library: Qt's enums from the host's Qt headers only.
#include "taajlogic.h"

#include <cstdio>
#include <cstring>
#include <string>

using namespace taajlogic;

static int failures = 0;

#define CHECK(cond)                                                                    \
    do {                                                                               \
        if (!(cond)) {                                                                 \
            std::printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);                \
            failures++;                                                                \
        }                                                                              \
    } while (0)

static std::vector<KeyEvent> bytesOf(KeyAssembler &k, const char *s)
{
    return k.bytes(reinterpret_cast<const uint8_t *>(s), std::strlen(s));
}

static void keys()
{
    CHECK(qtKey(30) == Qt::Key_A);
    CHECK(qtKey(1) == Qt::Key_Escape);
    CHECK(qtKey(28) == Qt::Key_Return);
    CHECK(qtKey(96) == Qt::Key_Enter);
    CHECK(qtKey(14) == Qt::Key_Backspace);
    CHECK(qtKey(105) == Qt::Key_Left);
    CHECK(qtKey(111) == Qt::Key_Delete);
    CHECK(qtKey(88) == Qt::Key_F12);
    CHECK(qtKey(11) == Qt::Key_0);
    CHECK(qtKey(2) == Qt::Key_1);
    CHECK(qtKey(0) == 0);
    CHECK(qtKey(255) == 0);
    CHECK(qtKey(300) == 0);

    CHECK(keypad(79) && keypad(96) && keypad(55) && !keypad(2) && !keypad(28));
    CHECK(modifiers(0, 30) == Qt::NoModifier);
    CHECK(modifiers(SHIFT | CONTROL, 30) == (Qt::ShiftModifier | Qt::ControlModifier));
    CHECK(modifiers(ALT, 30) == Qt::AltModifier);
    CHECK(modifiers(SUPER, 30) == Qt::MetaModifier);
    CHECK(modifiers(0, 79) == Qt::KeypadModifier);

    auto t = [](const char *s) { return text(reinterpret_cast<const uint8_t *>(s), std::strlen(s)); };
    CHECK(t("a") == "a");
    CHECK(t("\xc3\xa9") == "\xc3\xa9"); // é
    CHECK(t("\xe2\x82\xac") == "\xe2\x82\xac"); // €
    CHECK(t("\r").empty());
    CHECK(t("\x1b[A").empty());
    CHECK(t("\x7f").empty());
    CHECK(t("\x01").empty());
    CHECK(t("\xc3").empty());          // cut short
    CHECK(t("\xc0\xaf").empty());      // overlong
    CHECK(t("\xed\xa0\x80").empty());  // a surrogate
    CHECK(t("\xf4\x90\x80\x80").empty()); // past U+10FFFF
    CHECK(t("").empty());

    CHECK(keyFor(30, "a") == Qt::Key_A);
    CHECK(keyFor(30, "A") == Qt::Key_A);
    CHECK(keyFor(2, "!") == Qt::Key_Exclam);
    CHECK(keyFor(18, "\xc3\xa9") == 0xc9); // é: É
    CHECK(keyFor(0, "\xc3\xb7") == 0xf7);  // ÷ has no capital
    CHECK(keyFor(0, "\xc3\xbf") == 0xff);  // ÿ: its capital is not Latin-1
    CHECK(keyFor(28, "") == Qt::Key_Return);
    CHECK(keyFor(200, "") == Qt::Key_unknown);
    CHECK(keyFor(18, "\xe2\x82\xac") == Qt::Key_E); // not Latin-1: the code's
}

static void assembler()
{
    KeyAssembler k;
    // a: its code, then its byte: one press with "a", then the release.
    auto out = k.keycode(30, true, 0);
    CHECK(out.empty());
    out = bytesOf(k, "a");
    CHECK(out.size() == 1 && out[0].press && out[0].key == Qt::Key_A && out[0].text == "a" && !out[0].autorepeat
          && out[0].code == 30);
    out = k.keycode(30, false, 0);
    CHECK(out.size() == 1 && !out[0].press && out[0].key == Qt::Key_A && out[0].text.empty());

    // Shift alone: its press goes when the next code comes.
    out = k.keycode(42, true, SHIFT);
    CHECK(out.empty());
    out = k.keycode(30, true, SHIFT);
    CHECK(out.size() == 1 && out[0].press && out[0].key == Qt::Key_Shift && out[0].modifiers == Qt::ShiftModifier);
    out = bytesOf(k, "A");
    CHECK(out.size() == 1 && out[0].key == Qt::Key_A && out[0].text == "A" && out[0].modifiers == Qt::ShiftModifier);

    // A repeat: a second down with no up.
    k.keycode(30, false, SHIFT);
    k.keycode(42, false, 0);
    k.keycode(14, true, 0);
    out = bytesOf(k, "\x7f");
    CHECK(out.size() == 1 && out[0].key == Qt::Key_Backspace && out[0].text.empty() && !out[0].autorepeat);
    k.keycode(14, true, 0);
    out = bytesOf(k, "\x7f");
    CHECK(out.size() == 1 && out[0].autorepeat);
    out = k.keycode(14, false, 0);
    CHECK(out.size() == 1 && !out[0].press);

    // A held press is sent by flush, with no text.
    k.keycode(105, true, 0);
    out = k.flush();
    CHECK(out.size() == 1 && out[0].press && out[0].key == Qt::Key_Left);
    CHECK(k.flush().empty());

    // Shift+Tab is Backtab, on the press (Tab makes no text) and the
    // release; Tab alone stays Tab.
    k.keycode(15, true, SHIFT);
    out = bytesOf(k, "\t");
    CHECK(out.size() == 1 && out[0].press && out[0].key == Qt::Key_Backtab && out[0].text.empty());
    out = k.keycode(15, false, SHIFT);
    CHECK(out.size() == 1 && !out[0].press && out[0].key == Qt::Key_Backtab);
    k.keycode(15, true, 0);
    out = k.flush();
    CHECK(out.size() == 1 && out[0].key == Qt::Key_Tab);
    out = k.keycode(15, false, 0);
    CHECK(out.size() == 1 && out[0].key == Qt::Key_Tab);
    // Shift let go before Tab: the release is still Backtab, once.
    k.keycode(15, true, SHIFT);
    k.flush();
    out = k.keycode(15, false, 0);
    CHECK(out.size() == 1 && out[0].key == Qt::Key_Backtab);
    k.keycode(15, true, 0);
    k.flush();
    out = k.keycode(15, false, 0);
    CHECK(out.size() == 1 && out[0].key == Qt::Key_Tab);
    // Focus lost between them: reset forgets the Backtab.
    k.keycode(15, true, SHIFT);
    k.flush();
    k.reset();
    out = k.keycode(15, false, 0);
    CHECK(out.size() == 1 && out[0].key == Qt::Key_Tab);
    CHECK(keyFor(15, "", Qt::ShiftModifier) == Qt::Key_Backtab);
    CHECK(keyFor(30, "A", Qt::ShiftModifier) == Qt::Key_A);

    // held(): a press waiting for its text, and nothing after it goes.
    CHECK(!k.held());
    k.keycode(30, true, 0);
    CHECK(k.held());
    out = bytesOf(k, "a");
    CHECK(!k.held() && out.size() == 1 && out[0].text == "a");
    k.keycode(30, false, 0);
    k.keycode(30, true, 0);
    out = k.flush();
    CHECK(!k.held() && out.size() == 1 && out[0].text.empty());
    k.keycode(30, false, 0);

    // Text with no key: an input method's.
    out = bytesOf(k, "\xe6\x97\xa5");
    CHECK(out.size() == 2 && out[0].press && !out[1].press && out[0].text == "\xe6\x97\xa5"
          && out[0].key == Qt::Key_unknown && out[0].code == 0);
    // Not text, with no key: nothing.
    CHECK(bytesOf(k, "\x1b[A").empty());

    // After reset, a down is not a repeat.
    k.keycode(30, true, 0);
    k.flush();
    k.reset();
    k.keycode(30, true, 0);
    out = k.flush();
    CHECK(out.size() == 1 && !out[0].autorepeat);

    // Codes past the table: told, never kept.
    out = k.keycode(400, true, 0);
    out = k.flush();
    CHECK(out.size() == 1 && out[0].key == Qt::Key_unknown);
    out = k.keycode(400, false, 0);
    CHECK(out.size() == 1 && !out[0].press);
}

static void mouse()
{
    CHECK(buttons(0) == Qt::NoButton);
    CHECK(buttons(1) == Qt::LeftButton);
    CHECK(buttons(2) == Qt::RightButton);
    CHECK(buttons(4) == Qt::MiddleButton);
    CHECK(buttons(7) == (Qt::LeftButton | Qt::RightButton | Qt::MiddleButton));

    auto out = pointer(0, 0);
    CHECK(out.size() == 1 && out[0].kind == MouseEvent::Move && out[0].state == Qt::NoButton);
    out = pointer(0, 1);
    CHECK(out.size() == 1 && out[0].kind == MouseEvent::Press && out[0].button == Qt::LeftButton
          && out[0].state == Qt::LeftButton);
    out = pointer(1, 1);
    CHECK(out.size() == 1 && out[0].kind == MouseEvent::Move && out[0].state == Qt::LeftButton);
    out = pointer(1, 0);
    CHECK(out.size() == 1 && out[0].kind == MouseEvent::Release && out[0].button == Qt::LeftButton
          && out[0].state == Qt::NoButton);
    // Left let go and right pressed at once: the release first.
    out = pointer(1, 2);
    CHECK(out.size() == 2 && out[0].kind == MouseEvent::Release && out[0].button == Qt::LeftButton
          && out[0].state == Qt::NoButton && out[1].kind == MouseEvent::Press && out[1].button == Qt::RightButton
          && out[1].state == Qt::RightButton);
    out = pointer(0, 5);
    CHECK(out.size() == 2 && out[0].button == Qt::LeftButton && out[1].button == Qt::MiddleButton
          && out[1].state == (Qt::LeftButton | Qt::MiddleButton));
    // Bits past the three are not buttons.
    out = pointer(0, 8);
    CHECK(out.size() == 1 && out[0].kind == MouseEvent::Move);

    CHECK(wheelAngle(1) == 120 && wheelAngle(-2) == -240 && wheelAngle(0) == 0);
}

static void pixels()
{
    Rect r = clip(Rect{-5, -5, 10, 10}, 100, 100);
    CHECK(r.x == 0 && r.y == 0 && r.width == 5 && r.height == 5);
    r = clip(Rect{95, 90, 10, 20}, 100, 100);
    CHECK(r.x == 95 && r.y == 90 && r.width == 5 && r.height == 10);
    CHECK(clip(Rect{100, 0, 5, 5}, 100, 100).empty());
    CHECK(clip(Rect{0, 0, 0, 5}, 100, 100).empty());
    CHECK(clip(Rect{2147483000, 0, 2000, 5}, 100, 100).empty());
    r = clip(Rect{-2147483000, 0, 2147483647, 5}, 100, 100);
    CHECK(r.x == 0 && r.width == 100);
    CHECK(clip(Rect{0, 0, 10, 10}, 0, 100).empty());

    Format rgb{8, 16, 8, 8, 8, 0};
    Format bgr{8, 0, 8, 8, 8, 16};
    Format r565{5, 11, 6, 5, 5, 0};
    CHECK(sameAsRgb32(rgb) && !sameAsRgb32(bgr) && !sameAsRgb32(r565));
    CHECK(!sameAsRgb32(Format{8, 16, 8, 8, 8, 24})); // blue alone elsewhere
    CHECK(pack(0xff123456, rgb) == 0x123456);
    CHECK(pack(0xff123456, bgr) == 0x563412);
    CHECK(pack(0xffffffff, r565) == 0xffff);
    CHECK(pack(0xff800000, r565) == 0x8000);
    CHECK(pack(0xffffffff, Format{9, 0, 8, 8, 8, 16}) == 0xffff00); // a size over 8: that part is 0

    uint32_t source[4 * 3];
    for (int i = 0; i < 12; i++)
        source[i] = 0xff000000u | static_cast<uint32_t>(i + 1);
    uint32_t target[5 * 2] = {};
    // A 4x3 image into a 3x2 window with stride 5: cut to 3x2.
    r = copy(source, 4, 4, 3, target, 5, 3, 2, rgb, Rect{0, 0, 4, 3});
    CHECK(r.x == 0 && r.y == 0 && r.width == 3 && r.height == 2);
    CHECK(target[0] == 0xff000001 && target[2] == 0xff000003 && target[3] == 0 && target[5] == 0xff000005
          && target[7] == 0xff000007 && target[8] == 0);
    uint32_t target2[4 * 3] = {};
    r = copy(source, 4, 4, 3, target2, 4, 4, 3, bgr, Rect{1, 1, 2, 1});
    CHECK(r.x == 1 && r.y == 1 && r.width == 2 && r.height == 1);
    CHECK(target2[5] == 0x060000 && target2[6] == 0x070000 && target2[4] == 0 && target2[7] == 0 && target2[1] == 0);
    CHECK(copy(nullptr, 4, 4, 3, target2, 4, 4, 3, rgb, Rect{0, 0, 1, 1}).empty());
    CHECK(copy(source, 4, 4, 3, target2, 4, 4, 3, rgb, Rect{4, 0, 1, 1}).empty());
}

static void pacing()
{
    FramePacer p;
    CHECK(p.requested());           // nothing on its way: at once
    p.presented();
    CHECK(!p.requested());          // one on its way: wait
    CHECK(!p.requested());
    CHECK(p.answered());            // shown: the update now, once
    CHECK(!p.answered());
    CHECK(p.outstanding() == 0);
    p.presented();
    p.presented();                  // two before an answer (an expose's flush)
    CHECK(!p.requested());
    CHECK(!p.answered());           // one still on its way
    CHECK(p.answered());
    p.presented();
    p.reset();                      // the display started again
    CHECK(p.outstanding() == 0 && p.requested());
    CHECK(!p.answered());           // a late answer: nothing
}

static void popups()
{
    // Qt's window types: ToolTip holds Popup's bits, and is not a menu.
    CHECK(popupOf(Qt::Popup, true) == Popup::Menu);
    CHECK(popupOf(Qt::Popup, false) == Popup::Menu);
    CHECK(popupOf(Qt::ToolTip, false) == Popup::Tooltip);
    CHECK(popupOf(Qt::ToolTip | Qt::BypassGraphicsProxyWidget, true) == Popup::Tooltip);
    CHECK(popupOf(Qt::Popup | Qt::FramelessWindowHint | Qt::NoDropShadowWindowHint, true) == Popup::Menu);
    CHECK(popupOf(Qt::Dialog, true) == Popup::Dialog);
    CHECK(popupOf(Qt::Sheet, true) == Popup::Dialog);
    CHECK(popupOf(Qt::Dialog, false) == Popup::None);
    CHECK(popupOf(Qt::Window, true) == Popup::None);
    CHECK(popupOf(Qt::Tool, true) == Popup::None);
    CHECK(popupOf(Qt::SplashScreen, false) == Popup::None);
    // A menu bar's menu below its item, at a point.
    PopupAsk a = popupAsk(10, 25, 480, 360, false);
    CHECK(a.edge == 0 && a.x == 10 && a.y == 25 && a.width == 0);
    // A submenu right of a line across its parent to where Qt put it
    // (Fusion overlaps the parent by a few pixels): a flip goes left of
    // the whole parent.
    a = popupAsk(88, 4, 94, 69, true);
    CHECK(a.edge == 1 && a.x == 0 && a.y == 4 && a.width == 88);
    // Qt flipped it left itself (x negative): the parent's width - the
    // display chooses the side.
    a = popupAsk(-84, 4, 94, 69, true);
    CHECK(a.edge == 1 && a.x == 0 && a.width == 94);
    a = popupAsk(500, 10, 94, 69, true);
    CHECK(a.edge == 1 && a.width == 94 && a.y == 10);
    // Past the parent: clipped into it (a tool tip below the pointer at
    // the window's foot; a menu Qt slid left of the window).
    a = popupAsk(30, 380, 480, 360, false);
    CHECK(a.x == 30 && a.y == 360);
    a = popupAsk(-15, -3, 480, 360, false);
    CHECK(a.x == 0 && a.y == 0);
}

static void submenus()
{
    // The File menu at (201, 193), 94x69.
    const std::vector<Rect> one{{201, 193, 94, 69}};
    CHECK(submenuOf(one, Rect{289, 193, 84, 48}) == 0);  // Fusion's overlap, right
    CHECK(submenuOf(one, Rect{295, 230, 84, 48}) == 0);  // exactly beside, lower item
    CHECK(submenuOf(one, Rect{123, 193, 84, 48}) == 0);  // flipped left (right at 207)
    CHECK(submenuOf(one, Rect{201, 193, 84, 48}) == -1); // over it: a menu bar's next menu at the same place
    CHECK(submenuOf(one, Rect{260, 193, 94, 69}) == -1); // the menu bar's Edit menu, beside File's item
    CHECK(submenuOf(one, Rect{289, 262, 84, 48}) == -1); // below the menu's foot
    CHECK(submenuOf(one, Rect{289, 170, 84, 48}) == -1); // above its top
    CHECK(submenuOf({}, Rect{289, 193, 84, 48}) == -1);
    // Two open, top first: the submenu's own submenu goes with the top.
    const std::vector<Rect> two{{289, 193, 84, 48}, {201, 193, 94, 69}};
    CHECK(submenuOf(two, Rect{367, 200, 60, 40}) == 0);
    CHECK(submenuOf(two, Rect{289, 210, 84, 48}) == 1);
    // Over Qt's list, bottom first, without the asking window itself;
    // `self`: how many of the list were below it. File opened again (a move or resize)
    // while its Recent is open beside it at the first item's height:
    // File's own rect, against Recent, passes the flipped side and the
    // level test - only the popups below File count, and there are none.
    const Rect file{201, 193, 94, 69}, recentOpen{289, 193, 84, 48};
    CHECK(submenuOf({recentOpen}, file) == 0); // the trap, unguarded
    CHECK(submenuAmong({recentOpen}, 0, file) == -1);
    // Not listed yet (a first show): all count, the top first.
    CHECK(submenuAmong({file}, -1, recentOpen) == 0);
    CHECK(submenuAmong({file, recentOpen}, -1, Rect{367, 200, 60, 40}) == 1);
    CHECK(submenuAmong({file, recentOpen}, -1, Rect{289, 210, 84, 48}) == 0);
    // Recent opened again, listed above File: File still its menu.
    CHECK(submenuAmong({file}, 1, Rect{289, 214, 84, 48}) == 0);
    // A third menu above Recent, Recent opened again: still File.
    CHECK(submenuAmong({file, Rect{367, 200, 60, 40}}, 1, Rect{289, 193, 84, 48}) == 0);
    CHECK(submenuAmong({}, -1, recentOpen) == -1);
    CHECK(submenuAmong({file}, 5, recentOpen) == 0); // past the end: all
    // Attempts: a queued close of an old one is stale.
    Attempts attempts;
    const unsigned first = attempts.next();
    CHECK(attempts.current(first));
    const unsigned second = attempts.next();
    CHECK(!attempts.current(first) && attempts.current(second));
}

int main()
{
    keys();
    popups();
    submenus();
    assembler();
    mouse();
    pixels();
    pacing();
    if (failures) {
        std::printf("logic-test: %d failed\n", failures);
        return 1;
    }
    std::printf("logic-test: all passed\n");
    return 0;
}
