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
    : QPlatformWindow(window), m_size(sides(window->geometry().size())), m_id(nextId++)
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
    m_window = taaj_window_open(title.constData(), m_size.width(), m_size.height());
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
}

void QTaajWindow::setVisible(bool visible)
{
    if (visible) {
        openWindow();
    } else {
        closeWindow();
        QWindowSystemInterface::handleExposeEvent(window(), QRegion());
        if (QGuiApplication::focusWindow() == window())
            QWindowSystemInterface::handleFocusWindowChanged(nullptr, Qt::ActiveWindowFocusReason);
    }
}

void QTaajWindow::setGeometry(const QRect &rect)
{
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
