// qtaaj.h - Qt's platform plugin for TheTaaJ (ports/qt/qpa, qt-1): Qt's
// windows as the display's, through libc's taaj/window.h. Modelled on
// qtbase's minimal and offscreen plugins.
//
//   QTaajIntegration   the platform: one screen, windows, backing
//                      stores, FreeType's fonts from /fonts/sans,
//                      /fonts/serif and /fonts, Qt's Unix event loop
//                      (poll), the clipboard
//   QTaajScreen        the screen; its size is not told to programs by
//                      the display, so QT_QPA_TAAJ_SCREEN=WxH or
//                      1280x800 (windows open where the display puts
//                      them, whatever this says)
//   QTaajWindow        one top-level window: a taaj_window opened when
//                      Qt shows it and closed when Qt hides it; its
//                      events read when taaj_window_fd is readable
//                      (QSocketNotifier) and handed to Qt
//                      (QWindowSystemInterface); frames presented and
//                      paced by the display's answers
//   QTaajBackingStore  Qt draws widgets into a QImage of its own
//                      (Format_RGB32); flush copies the parts drawn into
//                      the window's pixels and presents them
//
// The logic that needs no window is in taajlogic.cpp, tested on the
// host (logic-test.cpp).
//
// Popups and dialogs (qt-popup-2, K233): a Qt::Popup window (QMenu,
// QComboBox's list) opens as the display's MENU of the window Qt shows it
// for, a Qt::ToolTip as its TOOLTIP, a dialog with a transient parent as
// its DIALOG (taaj_window_popup) - placed by the display, which says where
// (PLACED) and ends them (POPUP_DONE: Qt is told the popup closed).
//
// Not done (qt-1's journal): the pointer's shape,
// moves with no button held (the display sends none), input methods
// beyond committed text, OpenGL, the display's themes and high contrast,
// native child windows (a widget's own QWindow inside a top-level).
#ifndef QTAAJ_H
#define QTAAJ_H

#include "taajlogic.h"

#include <QtCore/QObject>
#include <QtCore/QPointer>
#include <QtCore/QScopedPointer>
#include <QtCore/QTimer>
#include <QtGui/QImage>
#include <qpa/qplatformbackingstore.h>
#include <qpa/qplatformintegration.h>
#include <qpa/qplatformscreen.h>
#include <qpa/qplatformwindow.h>

extern "C" {
#include <taaj/window.h>
}

QT_BEGIN_NAMESPACE

class QSocketNotifier;

class QTaajScreen : public QPlatformScreen
{
public:
    explicit QTaajScreen(QSize size) : m_size(size) {}
    QRect geometry() const override { return QRect(QPoint(0, 0), m_size); }
    int depth() const override { return 32; }
    QImage::Format format() const override { return QImage::Format_RGB32; }
    QSizeF physicalSize() const override;
    QString name() const override { return QStringLiteral("taaj"); }

private:
    QSize m_size;
};

class QTaajWindow : public QObject, public QPlatformWindow
{
    Q_OBJECT
public:
    explicit QTaajWindow(QWindow *window);
    ~QTaajWindow() override;

    void setVisible(bool visible) override;
    void setGeometry(const QRect &rect) override;
    void setWindowTitle(const QString &title) override;
    void requestUpdate() override;
    WId winId() const override { return m_id; }
    bool isExposed() const override { return m_window != nullptr && m_exposed; }

    // The backing store's flush: `region` of `image` into the window's
    // pixels, and presented.
    void show(const QImage &image, const QRegion &region);

private:
    void openWindow();
    // A popup or dialog (qt-popup-2): true if this window is one and was
    // answered - m_window open, or refused and Qt told; false to open an
    // ordinary window (none of them, or a dialog the display refused).
    bool openPopup(const QByteArray &title);
    QTaajWindow *popupParent() const;
    void closeWindow();
    void drain();
    void handle(const struct taaj_window_event &event);
    void keys(const std::vector<taajlogic::KeyEvent> &events);
    void clipboard(int kind, uint32_t length);
    void pacedUpdate();
    QRect full() const { return QRect(QPoint(0, 0), m_size); }

    taaj_window *m_window = nullptr;
    QSocketNotifier *m_notifier = nullptr;
    // What it is to the display (qt-popup-2), and - a menu or tool tip -
    // the window it is placed against: PLACED is from its top-left.
    taajlogic::Popup m_popup = taajlogic::Popup::None;
    QPointer<QWindow> m_parent;
    // The window it was first opened for, while shown: a move or resize
    // opens it again for the same one (qt-popup-2's third review: not
    // its own submenu, found beside it).
    QPointer<QWindow> m_shownFor;
    bool m_reopening = false;
    // Where and how big Qt last asked it to be, and what it was opened
    // for: a menu or tool tip Qt moves or resizes once open is opened
    // again there, once for a resize and a move together (the display has
    // no move or resize for popups; QToolTip reuses its label).
    QRect m_asked;
    QRect m_openedFor;
    bool m_reopenDue = false;
    // Its attempts to open: a refusal's queued close is for its own.
    taajlogic::Attempts m_attempts;
    QSize m_size;
    WId m_id;
    bool m_exposed = false;
    uint8_t m_buttons = 0;
    uint8_t m_modifiers = 0;
    taajlogic::KeyAssembler m_keys;
    taajlogic::FramePacer m_pacer;
    // An update held for a frame's answer is given anyway after this
    // long: an answer lost must not stop the window drawing.
    QTimer m_answerLate;
    // A key press held for its KEY bytes is given without text after
    // this long (taajlogic::KeyAssembler): the display sends the two as
    // two messages, which may come in two reads.
    QTimer m_keyLate;
};

class QTaajBackingStore : public QPlatformBackingStore
{
public:
    explicit QTaajBackingStore(QWindow *window) : QPlatformBackingStore(window) {}
    QPaintDevice *paintDevice() override { return &m_image; }
    void flush(QWindow *window, const QRegion &region, const QPoint &offset) override;
    void resize(const QSize &size, const QRegion &staticContents) override;
    QImage toImage() const override { return m_image; }

private:
    QImage m_image;
};

class QTaajIntegration : public QPlatformIntegration
{
public:
    QTaajIntegration();
    ~QTaajIntegration() override;

    void initialize() override;
    bool hasCapability(Capability cap) const override;
    QPlatformWindow *createPlatformWindow(QWindow *window) const override;
    QPlatformBackingStore *createPlatformBackingStore(QWindow *window) const override;
    QAbstractEventDispatcher *createEventDispatcher() const override;
    QPlatformFontDatabase *fontDatabase() const override;

private:
    QTaajScreen *m_screen = nullptr;
    mutable QScopedPointer<QPlatformFontDatabase> m_fonts;
};

QT_END_NAMESPACE

#endif
