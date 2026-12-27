// qtaaj.cpp - see qtaaj.h.
#include "qtaaj.h"

#include <QtCore/QByteArray>
#include <QtCore/QDir>
#include <QtCore/QFile>
#include <QtCore/QFileInfo>
#include <QtCore/QPointer>
#include <QtCore/QSocketNotifier>
#include <QtCore/qloggingcategory.h>
#include <QtGui/QClipboard>
#include <QtGui/QGuiApplication>
#include <QtGui/QWindow>
#include <QtGui/private/qfreetypefontdatabase_p.h>
#include <QtGui/private/qguiapplication_p.h>
#include <QtGui/private/qgenericunixeventdispatcher_p.h>
#include <qpa/qwindowsysteminterface.h>

#include <cerrno>
#include <cstdlib>
#include <cstring>
#include <vector>

QT_BEGIN_NAMESPACE

Q_LOGGING_CATEGORY(lcTaaj, "qt.qpa.taaj")

namespace {

// A side of a window, as the display takes it: 1 to TAAJ_WINDOW_SIZE_MAX.
int side(int value)
{
    return qBound(1, value, TAAJ_WINDOW_SIZE_MAX);
}

QSize sides(QSize size)
{
    return QSize(side(size.width()), side(size.height()));
}

// "WxH" (QT_QPA_TAAJ_SCREEN), or `fallback` if it is not one.
QSize screenSize(const QByteArray &said, QSize fallback)
{
    const QList<QByteArray> parts = said.split('x');
    if (parts.size() != 2)
        return fallback;
    bool okW = false, okH = false;
    int w = parts[0].toInt(&okW), h = parts[1].toInt(&okH);
    if (!okW || !okH || w < 1 || h < 1 || w > 16384 || h > 16384)
        return fallback;
    return QSize(w, h);
}

WId nextId = 1;

} // namespace

QSizeF QTaajScreen::physicalSize() const
{
    // 96 dots an inch, as Qt takes a screen it is told nothing of.
    return QSizeF(m_size.width() * 25.4 / 96, m_size.height() * 25.4 / 96);
}

// ---- windows ----------------------------------------------------------------

QTaajWindow::QTaajWindow(QWindow *window)
    : QPlatformWindow(window), m_asked(window->geometry()), m_size(sides(window->geometry().size())), m_id(nextId++)
{
    m_answerLate.setSingleShot(true);
    m_answerLate.setInterval(250);
    QObject::connect(&m_answerLate, &QTimer::timeout, this, [this] {
        qCDebug(lcTaaj) << "a frame's answer is late: the update given anyway";
        m_pacer.reset();
        deliverUpdateRequest();
    });
    m_keyLate.setSingleShot(true);
    m_keyLate.setInterval(20);
    // What waits is read first: the KEY bytes may have come after the
    // notifier last fired; only a press still alone goes without text.
    QObject::connect(&m_keyLate, &QTimer::timeout, this, [this] {
        const QPointer<QTaajWindow> self(this);
        drain();
        if (self && m_keys.held()) {
            m_keyLate.stop();
            keys(m_keys.flush());
        }
    });
}

QTaajWindow::~QTaajWindow()
{
    closeWindow();
}

void QTaajWindow::openWindow()
{
    if (m_window)
        return;
    QByteArray title = window()->title().toUtf8();
    if (title.isEmpty())
        title = QCoreApplication::applicationName().toUtf8();
    if (openPopup(title)) {
        if (!m_window)
            return;
    } else {
        m_window = taaj_window_open(title.constData(), m_size.width(), m_size.height());
    }
    if (!m_window) {
        char words[65] = {};
        taaj_window_refused(words, sizeof words);
        qWarning("qt.qpa.taaj: the display did not open the window \"%s\" (%s%s%s)", title.constData(),
                 std::strerror(errno), words[0] ? ": " : "", words);
        return;
    }
    uint32_t w = 0, h = 0;
    taaj_window_pixels(m_window, &w, &h, nullptr);
    m_size = QSize(int(w), int(h));
    int fd = taaj_window_fd(m_window);
    if (fd < 0) {
        qWarning("qt.qpa.taaj: no descriptor for the window's events (%s)", std::strerror(errno));
    } else {
        m_notifier = new QSocketNotifier(fd, QSocketNotifier::Read, this);
        QObject::connect(m_notifier, &QSocketNotifier::activated, this, [this] { drain(); });
    }
    m_exposed = true;
    QPlatformWindow::setGeometry(QRect(geometry().topLeft(), m_size));
    QWindowSystemInterface::handleGeometryChange(window(), QRect(geometry().topLeft(), m_size));
    QWindowSystemInterface::handleExposeEvent(window(), QRegion(full()));
    // What came before the notifier was there (the focus).
    drain();
}

// The window a popup is shown for: its transient parent's (Qt gives
// QMenu's, QComboBox's list's and a tool tip's of a widget), else the one
// with the focus - open, and not this one.
QTaajWindow *QTaajWindow::popupParent() const
{
    QWindow *parent = window()->transientParent();
    if (!parent && QGuiApplication::focusWindow() != window())
        parent = QGuiApplication::focusWindow();
    // Opened again (a move or resize): for the window it was shown for.
    if (m_reopening && m_shownFor) {
        auto *first = static_cast<QTaajWindow *>(m_shownFor->handle());
        return first && first->m_window ? first : nullptr;
    }
    auto *w = parent ? static_cast<QTaajWindow *>(parent->handle()) : nullptr;
    if (!w || !w->m_window)
        return nullptr;
    // A menu whose transient parent is a window may be a submenu all the
    // same (`new QMenu(title, mainWindow)` added to a menu): its menu is
    // the open one of ours Qt put it beside (taajlogic::submenuAmong).
    // Qt's popups, top last - this one not among them on a first show
    // (QWidget shows it, then makes it the active popup); listed, only
    // those below it count.
    if (m_popup == taajlogic::Popup::Menu && w->m_popup != taajlogic::Popup::Menu) {
        std::vector<taajlogic::Rect> rects;
        std::vector<QTaajWindow *> menus;
        int self = -1;
        for (QWindow *each : QGuiApplicationPrivate::popup_list) {
            if (each == window()) {
                self = int(rects.size());
                continue;
            }
            auto *m = each ? static_cast<QTaajWindow *>(each->handle()) : nullptr;
            if (m && m->m_window && m->m_popup == taajlogic::Popup::Menu) {
                const QRect g = m->geometry();
                rects.push_back(taajlogic::Rect{g.x(), g.y(), g.width(), g.height()});
                menus.push_back(m);
            }
        }
        const QRect g = geometry();
        const int at = taajlogic::submenuAmong(rects, self, taajlogic::Rect{g.x(), g.y(), g.width(), g.height()});
        if (at >= 0)
            return menus[size_t(at)];
    }
    return w;
}

bool QTaajWindow::openPopup(const QByteArray &title)
{
    using taajlogic::Popup;
    m_popup = taajlogic::popupOf(window()->flags(), window()->transientParent() != nullptr);
    if (m_popup == Popup::None)
        return false;
    const unsigned attempt = m_attempts.next();
    m_openedFor = m_asked;
    QTaajWindow *parent = popupParent();
    const char *what = m_popup == Popup::Menu ? "menu" : m_popup == Popup::Tooltip ? "tool tip" : "dialog";
    if (parent && m_popup == Popup::Dialog) {
        m_window = taaj_window_popup(parent->m_window, TAAJ_POPUP_DIALOG, TAAJ_POPUP_BELOW, 0, 0, 0, 0,
                                     uint32_t(m_size.width()), uint32_t(m_size.height()), title.constData());
    } else if (parent) {
        // Qt placed it in its own idea of the screen: its place from the
        // parent's top-left there is the anchor.
        const QPoint at = geometry().topLeft() - parent->geometry().topLeft();
        const taajlogic::PopupAsk ask = taajlogic::popupAsk(at.x(), at.y(), parent->m_size.width(), parent->m_size.height(),
                                                            m_popup == Popup::Menu && parent->m_popup == Popup::Menu);
        m_window = taaj_window_popup(parent->m_window, m_popup == Popup::Menu ? TAAJ_POPUP_MENU : TAAJ_POPUP_TOOLTIP,
                                     ask.edge, ask.x, ask.y, uint32_t(ask.width), 0, uint32_t(m_size.width()),
                                     uint32_t(m_size.height()), title.constData());
        m_parent = parent->window();
        if (!m_reopening)
            m_shownFor = parent->window();
    }
    if (m_window)
        return true;
    char words[65] = {};
    if (parent)
        taaj_window_refused(words, sizeof words);
    else
        std::strcpy(words, "no window of the program's to show it for");
    // A dialog refused (its window put away, covering the screen): an
    // ordinary window after all - Qt's dialog is still seen and answered
    // (a modal one would otherwise hold its program with nothing shown).
    if (m_popup == Popup::Dialog) {
        qCDebug(lcTaaj, "the dialog \"%s\" opens as a window of its own (%s)", title.constData(), words);
        m_popup = Popup::None;
        return false;
    }
    // A menu or tool tip refused (its window not focused, too big): not
    // shown - Qt is told it closed, later (this is inside its show).
    qCDebug(lcTaaj, "the %s \"%s\" was not shown (%s)", what, title.constData(), words);
    m_parent = nullptr;
    // Only if this attempt is still the last and nothing opened since:
    // Qt may show the window again before this runs, and it may open.
    QMetaObject::invokeMethod(
        this,
        [this, attempt] {
            if (m_attempts.current(attempt) && !m_window)
                QWindowSystemInterface::handleCloseEvent(window());
        },
        Qt::QueuedConnection);
    return true;
}

void QTaajWindow::closeWindow()
{
    if (!m_window)
        return;
    // Later, not now: this may run inside the notifier's own signal
    // (drain(), when the display has gone or a key closed the window).
    if (m_notifier) {
        m_notifier->setEnabled(false);
        m_notifier->deleteLater();
        m_notifier = nullptr;
    }
    // Closes the descriptor taaj_window_fd gave too.
    taaj_window_close(m_window);
    m_window = nullptr;
    m_exposed = false;
    m_answerLate.stop();
    m_pacer.reset();
    // A press held for its text goes with the window (closeWindow may
    // run in the destructor: nothing more is given to a window going).
    m_keyLate.stop();
    m_keys.reset();
    m_buttons = 0;
    m_modifiers = 0;
    m_parent = nullptr;
}

void QTaajWindow::setVisible(bool visible)
{
    if (visible) {
        openWindow();
    } else {
        closeWindow();
        m_shownFor = nullptr;
        QWindowSystemInterface::handleExposeEvent(window(), QRegion());
        if (QGuiApplication::focusWindow() == window())
            QWindowSystemInterface::handleFocusWindowChanged(nullptr, Qt::ActiveWindowFocusReason);
    }
}

void QTaajWindow::setGeometry(const QRect &rect)
{
    // A menu or tool tip Qt moves or resizes while open (QToolTip's label
    // given new text, a completer's list): opened again where Qt asks -
    // the display has no move or resize for popups - on the next turn of
    // the event loop, so that a resize and the move after it (QToolTip's
    // reuse) open it again once. Qt's own rect asked again (after PLACED
    // corrected it), or the placed one, changes nothing.
    const bool placed = m_popup == taajlogic::Popup::Menu || m_popup == taajlogic::Popup::Tooltip;
    if (m_window && placed) {
        m_asked = rect;
        if (m_reopenDue)
            return;
        m_reopenDue = true;
        QMetaObject::invokeMethod(
            this,
            [this] {
                m_reopenDue = false;
                if (!m_window || m_asked == m_openedFor || m_asked == geometry())
                    return;
                closeWindow();
                m_size = sides(m_asked.size());
                QPlatformWindow::setGeometry(QRect(m_asked.topLeft(), m_size));
                m_reopening = true;
                openWindow();
                m_reopening = false;
            },
            Qt::QueuedConnection);
        return;
    }
    m_asked = rect;
    if (!m_window) {
        // Not open yet: opened at this size.
        m_size = sides(rect.size());
        QPlatformWindow::setGeometry(QRect(rect.topLeft(), m_size));
        QWindowSystemInterface::handleGeometryChange(window(), QRect(rect.topLeft(), m_size));
        return;
    }
    // Open: the display decides the size (it takes new pixels only when
    // it asks, by a RESIZE), so Qt is told the size it has.
    QPlatformWindow::setGeometry(QRect(rect.topLeft(), m_size));
    QWindowSystemInterface::handleGeometryChange(window(), QRect(rect.topLeft(), m_size));
}

void QTaajWindow::setWindowTitle(const QString &title)
{
    if (m_window)
        taaj_window_set_title(m_window, title.toUtf8().constData());
}

void QTaajWindow::requestUpdate()
{
    if (!m_window || m_pacer.requested()) {
        QPlatformWindow::requestUpdate();
        return;
    }
    // A frame is on its way to the screen: the update when it is shown.
    if (!m_answerLate.isActive())
        m_answerLate.start();
}

void QTaajWindow::pacedUpdate()
{
    m_answerLate.stop();
    // Not from inside drain(): the update draws and presents.
    QMetaObject::invokeMethod(this, [this] { deliverUpdateRequest(); }, Qt::QueuedConnection);
}

void QTaajWindow::show(const QImage &image, const QRegion &region)
{
    if (!m_window || image.isNull() || image.format() != QImage::Format_RGB32)
        return;
    uint32_t width = 0, height = 0;
    size_t stride = 0;
    uint32_t *pixels = taaj_window_pixels(m_window, &width, &height, &stride);
    if (!pixels)
        return;
    struct taaj_window_format f;
    taaj_window_format(m_window, &f);
    const taajlogic::Format format{f.red_size, f.red_shift, f.green_size, f.green_shift, f.blue_size, f.blue_shift};
    QRect drawn;
    for (const QRect &r : region) {
        taajlogic::Rect done = taajlogic::copy(reinterpret_cast<const uint32_t *>(image.constBits()),
                                               size_t(image.bytesPerLine() / 4), image.width(), image.height(), pixels,
                                               stride, int(width), int(height), format,
                                               taajlogic::Rect{r.x(), r.y(), r.width(), r.height()});
        if (!done.empty())
            drawn |= QRect(done.x, done.y, done.width, done.height);
    }
    if (drawn.isEmpty())
        return;
    taaj_window_present(m_window, drawn.x(), drawn.y(), uint32_t(drawn.width()), uint32_t(drawn.height()));
    m_pacer.presented();
}

void QTaajWindow::drain()
{
    // An event handled may close the window and delete this (a copy's
    // Ctrl+C, given at once, whose handler deletes the window).
    const QPointer<QTaajWindow> self(this);
    while (m_window) {
        int waiting = taaj_window_wait(m_window, 0);
        if (waiting == 0)
            break;
        struct taaj_window_event event;
        if (waiting < 0 || taaj_window_event(m_window, &event) < 0) {
            // A dialog ends with its window: the display closes its
            // channel, saying nothing (k233-popups.md) - not a fault. Any
            // other error still is.
            if (m_popup == taajlogic::Popup::Dialog && errno == EPIPE) {
                qCDebug(lcTaaj) << "the dialog ended with its window";
                closeWindow();
                QWindowSystemInterface::handleCloseEvent(window());
                return;
            }
            qWarning("qt.qpa.taaj: the display has gone: the window \"%s\" closed",
                     qPrintable(window()->title()));
            closeWindow();
            QWindowSystemInterface::handleCloseEvent(window());
            return;
        }
        handle(event);
        if (!self)
            return;
    }
    // A press held waits a little for its KEY bytes, which the display
    // sends as a second message: given by the timer if they do not come.
    if (m_keys.held())
        m_keyLate.start();
    else
        m_keyLate.stop();
}

void QTaajWindow::handle(const struct taaj_window_event &event)
{
    if (event.kind != TAAJ_WINDOW_KEY && event.kind != TAAJ_WINDOW_KEYCODE)
        keys(m_keys.flush());
    switch (event.kind) {
    case TAAJ_WINDOW_KEY:
        keys(m_keys.bytes(event.u.key.bytes, event.u.key.length));
        break;
    case TAAJ_WINDOW_KEYCODE:
        m_modifiers = event.u.keycode.modifiers;
        keys(m_keys.keycode(event.u.keycode.code, event.u.keycode.down != 0, event.u.keycode.modifiers));
        break;
    case TAAJ_WINDOW_POINTER: {
        const QPointF local(event.u.pointer.x, event.u.pointer.y);
        const QPointF global = local + geometry().topLeft();
        const Qt::KeyboardModifiers mods = taajlogic::modifiers(m_modifiers, 0);
        for (const taajlogic::MouseEvent &m : taajlogic::pointer(m_buttons, event.u.pointer.buttons)) {
            const QEvent::Type type = m.kind == taajlogic::MouseEvent::Press     ? QEvent::MouseButtonPress
                                      : m.kind == taajlogic::MouseEvent::Release ? QEvent::MouseButtonRelease
                                                                                 : QEvent::MouseMove;
            QWindowSystemInterface::handleMouseEvent(window(), local, global, m.state, m.button, type, mods);
        }
        m_buttons = event.u.pointer.buttons & 7;
        break;
    }
    case TAAJ_WINDOW_WHEEL: {
        const QPointF local(event.u.wheel.x, event.u.wheel.y);
        QWindowSystemInterface::handleWheelEvent(window(), local, local + geometry().topLeft(), QPoint(),
                                                 QPoint(0, taajlogic::wheelAngle(event.u.wheel.clicks)),
                                                 taajlogic::modifiers(m_modifiers, 0));
        break;
    }
    case TAAJ_WINDOW_FOCUS:
        if (event.u.on) {
            QWindowSystemInterface::handleFocusWindowChanged(window(), Qt::ActiveWindowFocusReason);
        } else {
            m_keys.reset();
            m_modifiers = 0;
            if (QGuiApplication::focusWindow() == window())
                QWindowSystemInterface::handleFocusWindowChanged(nullptr, Qt::ActiveWindowFocusReason);
        }
        break;
    case TAAJ_WINDOW_CLOSE:
        QWindowSystemInterface::handleCloseEvent(window());
        break;
    case TAAJ_WINDOW_RESIZE: {
        const QSize asked = sides(QSize(int(event.u.resize.width), int(event.u.resize.height)));
        if (taaj_window_resize(m_window, uint32_t(asked.width()), uint32_t(asked.height())) == 0) {
            uint32_t w = 0, h = 0;
            taaj_window_pixels(m_window, &w, &h, nullptr);
            m_size = QSize(int(w), int(h));
            QPlatformWindow::setGeometry(QRect(geometry().topLeft(), m_size));
            QWindowSystemInterface::handleGeometryChange(window(), QRect(geometry().topLeft(), m_size));
            QWindowSystemInterface::handleExposeEvent(window(), QRegion(full()));
        }
        break;
    }
    case TAAJ_WINDOW_PLACED:
        // Where the display put the popup, from its parent's top-left:
        // Qt's idea of its place corrected - its pointer's positions on
        // the screen, a submenu's from it, follow.
        if (m_parent) {
            // The parent's platform geometry, as openPopup took it.
            const QRect parentAt = m_parent->handle() ? m_parent->handle()->geometry() : m_parent->geometry();
            const QRect placed(parentAt.topLeft() + QPoint(event.u.pointer.x, event.u.pointer.y), m_size);
            QPlatformWindow::setGeometry(placed);
            QWindowSystemInterface::handleGeometryChange(window(), placed);
        }
        break;
    case TAAJ_WINDOW_POPUP_DONE:
        // The display ended it (a press outside, its window changed,
        // replaced) and closes its channel: Qt closes the popup, as on
        // its own press outside - a menu chain, menu by menu.
        qCDebug(lcTaaj) << "the popup ended:" << event.u.on;
        closeWindow();
        QWindowSystemInterface::handleCloseEvent(window());
        return;
    case TAAJ_WINDOW_REDRAW:
        m_pacer.reset();
        QWindowSystemInterface::handleExposeEvent(window(), QRegion(full()));
        break;
    case TAAJ_WINDOW_SHOWN:
        if (m_pacer.answered())
            pacedUpdate();
        break;
    case TAAJ_WINDOW_COPY:
    case TAAJ_WINDOW_CUT:
        clipboard(event.kind, 0);
        break;
    case TAAJ_WINDOW_PASTE:
        clipboard(event.kind, event.u.paste.length);
        break;
    default:
        // CONTRAST, LIGHT, READER, BUFFERED and kinds this library does
        // not know: not yet Qt's (the journal's Not done).
        break;
    }
}

void QTaajWindow::keys(const std::vector<taajlogic::KeyEvent> &events)
{
    for (const taajlogic::KeyEvent &k : events) {
        QWindowSystemInterface::handleExtendedKeyEvent(window(), k.press ? QEvent::KeyPress : QEvent::KeyRelease,
                                                       k.key, k.modifiers, k.code, 0, 0,
                                                       QString::fromUtf8(k.text.data(), qsizetype(k.text.size())),
                                                       k.autorepeat);
    }
}

// The display's copy and paste (Ctrl+Shift+C, X and V, the display's
// own keys) through Qt's: a COPY is Ctrl+C given to the window at once,
// and what that put on Qt's clipboard - if anything - offered to the
// display; a PASTE puts the display's text on Qt's clipboard and gives
// the window Ctrl+V. Ctrl+C and Ctrl+V alone stay within the program, on
// Qt's own clipboard (QPlatformClipboard's, in the process).
void QTaajWindow::clipboard(int kind, uint32_t length)
{
    QClipboard *board = QGuiApplication::clipboard();
    if (!board || !m_window)
        return;
    // Given at once: a handler may close and delete the window, and this
    // with it - nothing of this is touched after unless `self` says it
    // is still there.
    const QPointer<QTaajWindow> self(this);
    QWindow *const target = window();
    auto press = [&self, target](int key) {
        QWindowSystemInterface::handleKeyEvent<QWindowSystemInterface::SynchronousDelivery>(
            target, QEvent::KeyPress, key, Qt::ControlModifier);
        if (self)
            QWindowSystemInterface::handleKeyEvent<QWindowSystemInterface::SynchronousDelivery>(
                target, QEvent::KeyRelease, key, Qt::ControlModifier);
    };
    if (kind == TAAJ_WINDOW_PASTE) {
        QByteArray text(qsizetype(qMin<uint32_t>(length, TAAJ_WINDOW_CLIPBOARD_MAX)), '\0');
        int got = taaj_window_clipboard_read(m_window, text.data(), size_t(text.size()));
        if (got < 0)
            return;
        text.truncate(got);
        board->setText(QString::fromUtf8(text));
        press(Qt::Key_V);
        return;
    }
    bool changed = false;
    QMetaObject::Connection watch = QObject::connect(board, &QClipboard::dataChanged, board, [&changed] { changed = true; });
    press(kind == TAAJ_WINDOW_CUT ? Qt::Key_X : Qt::Key_C);
    QObject::disconnect(watch);
    // Nothing selected, nothing copied: not answered, as the protocol
    // says ("or not at all if nothing is selected"); the window gone:
    // no one to answer.
    if (!changed || !self || !m_window)
        return;
    const QByteArray text = board->text().toUtf8();
    if (taaj_window_clipboard_offer(m_window, TAAJ_WINDOW_TEXT, text.constData(), size_t(text.size())) < 0)
        qCDebug(lcTaaj) << "the copy was not offered:" << std::strerror(errno);
}

// ---- backing store ----------------------------------------------------------

void QTaajBackingStore::resize(const QSize &size, const QRegion &)
{
    if (m_image.size() != size)
        m_image = QImage(size, QImage::Format_RGB32);
}

void QTaajBackingStore::flush(QWindow *window, const QRegion &region, const QPoint &offset)
{
    auto *w = static_cast<QTaajWindow *>(window->handle());
    // Top-level windows only: a native child's offset into its
    // top-level's image is not kept (qtaaj.h's Not done).
    if (!w || !offset.isNull())
        return;
    w->show(m_image, region);
}

// ---- the platform -----------------------------------------------------------

QTaajIntegration::QTaajIntegration() = default;

QTaajIntegration::~QTaajIntegration()
{
    if (m_screen)
        QWindowSystemInterface::handleScreenRemoved(m_screen);
}

void QTaajIntegration::initialize()
{
    m_screen = new QTaajScreen(screenSize(qgetenv("QT_QPA_TAAJ_SCREEN"), QSize(1280, 800)));
    QWindowSystemInterface::handleScreenAdded(m_screen, true);
}

bool QTaajIntegration::hasCapability(Capability cap) const
{
    switch (cap) {
    case ThreadedPixmaps:
    case MultipleWindows:
    case NonFullScreenWindows:
        return true;
    case OpenGL:
    case ThreadedOpenGL:
    case WindowManagement:
        return false;
    default:
        return QPlatformIntegration::hasCapability(cap);
    }
}

QPlatformWindow *QTaajIntegration::createPlatformWindow(QWindow *window) const
{
    return new QTaajWindow(window);
}

QPlatformBackingStore *QTaajIntegration::createPlatformBackingStore(QWindow *window) const
{
    return new QTaajBackingStore(window);
}

QAbstractEventDispatcher *QTaajIntegration::createEventDispatcher() const
{
    return createUnixEventDispatcher();
}

namespace {

// FreeType's fonts from TheTaaJ's places (tools/put-fonts.sh): the
// proportional families in /fonts/sans and /fonts/serif, the scripts'
// and the terminal's in /fonts - FreeType's own database reads one
// directory, QT_QPA_FONTDIR, which still wins when it is set.
class QTaajFontDatabase : public QFreeTypeFontDatabase
{
public:
    void populateFontDatabase() override
    {
        if (qEnvironmentVariableIsSet("QT_QPA_FONTDIR")) {
            QFreeTypeFontDatabase::populateFontDatabase();
            return;
        }
        int found = 0;
        for (const char *place : {"/fonts/sans", "/fonts/serif", "/fonts"}) {
            const QDir dir(QString::fromLatin1(place));
            const auto files = dir.entryInfoList({QStringLiteral("*.ttf"), QStringLiteral("*.otf")}, QDir::Files, QDir::Name);
            for (const QFileInfo &file : files) {
                addTTFile(QByteArray(), QFile::encodeName(file.absoluteFilePath()));
                found++;
            }
        }
        if (found == 0)
            qWarning("qt.qpa.taaj: no fonts in /fonts/sans, /fonts/serif or /fonts: text is not drawn");
    }

    QFont defaultFont() const override { return QFont(QStringLiteral("DejaVu Sans"), 10); }
};

} // namespace

QPlatformFontDatabase *QTaajIntegration::fontDatabase() const
{
    if (!m_fonts)
        m_fonts.reset(new QTaajFontDatabase);
    return m_fonts.data();
}

QT_END_NAMESPACE
