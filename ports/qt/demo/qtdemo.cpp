// qtdemo.cpp - Qt Widgets on TheTaaJ (ports/qt, qt-1): a text field, a
// list and two buttons in a window of the display's, through the TheTaaJ
// platform plugin (ports/qt/qpa). What it does is said on standard
// output, for ports/qt/qt-test.sh to check:
//
//   [qtdemo] window WxH, platform taaj, font FAMILY
//   [qtdemo] added: TEXT (N items)      Enter in the field, or Add
//   [qtdemo] selected: ROW TEXT         a row chosen (keys or pointer)
//   [qtdemo] pressed at X,Y on ROW      a button down in the list
//   [qtdemo] removed: TEXT (N items)    Remove (or Delete in the list)
//   [qtdemo] wheel: N                   the wheel over the list
//   [qtdemo] closed                     the window closed; exit 0
//
// And its popups (qt-popup-2, K233), each a window of the display's:
//
//   [qtdemo] menu: ITEM                 an item of the File menu (Alt+F)
//                                       or its Recent or More submenu
//                                       chosen
//   [qtdemo] menu closed                the File menu closed
//   [qtdemo] combo: TEXT                the colour list (F5 opens it)
//   [qtdemo] tool tip shown             F2: a tool tip below the field
//   [qtdemo] dialog WxH                 F3: a dialog of the window
//   [qtdemo] dialog closed              it closed (Escape)
//   [qtdemo] painted: NAME              a popup drawn, once each time it
//                                       is shown (file, recent, more,
//                                       colours, qtooltip_label): what qt-test.sh
//                                       waits for before a picture
//
// It starts with sixteen rows, "one" to "sixteen", so that the middle of
// the window - where the pointer starts, in qt-test.sh - is on a row.
#include <QtCore/QSet>
#include <QtCore/QTimer>
#include <QtCore/QtPlugin>
#include <QtGui/QFontInfo>
#include <QtGui/QGuiApplication>
#include <QtGui/QKeyEvent>
#include <QtGui/QMouseEvent>
#include <QtGui/QWheelEvent>
#include <QtWidgets/QApplication>
#include <QtWidgets/QComboBox>
#include <QtWidgets/QDialog>
#include <QtWidgets/QLabel>
#include <QtWidgets/QMenu>
#include <QtWidgets/QMenuBar>
#include <QtGui/QShortcut>
#include <QtWidgets/QToolTip>
#include <QtWidgets/QHBoxLayout>
#include <QtWidgets/QLineEdit>
#include <QtWidgets/QListWidget>
#include <QtWidgets/QPushButton>
#include <QtWidgets/QVBoxLayout>
#include <QtWidgets/QWidget>

#include <cstdio>

Q_IMPORT_PLUGIN(QTaajIntegrationPlugin)

namespace {

void say(const QString &words)
{
    std::printf("[qtdemo] %s\n", words.toUtf8().constData());
    std::fflush(stdout);
}

// The list's presses and wheel, said (the pointer reached Qt), from its
// viewport; Delete, from the list itself.
class Watch : public QObject
{
public:
    explicit Watch(QListWidget *list) : m_list(list) {}

protected:
    bool eventFilter(QObject *object, QEvent *event) override
    {
        if (object != m_list) {
            if (event->type() == QEvent::MouseButtonPress) {
                auto *e = static_cast<QMouseEvent *>(event);
                const QPoint at = e->position().toPoint();
                QListWidgetItem *item = m_list->itemAt(at);
                say(QStringLiteral("pressed at %1,%2 on %3")
                        .arg(at.x())
                        .arg(at.y())
                        .arg(item ? item->text() : QStringLiteral("nothing")));
            } else if (event->type() == QEvent::Wheel) {
                say(QStringLiteral("wheel: %1").arg(static_cast<QWheelEvent *>(event)->angleDelta().y()));
            }
        } else if (event->type() == QEvent::KeyPress && static_cast<QKeyEvent *>(event)->key() == Qt::Key_Delete
                   && m_list->currentItem()) {
            delete m_list->currentItem();
            return true;
        }
        return false;
    }

private:
    QListWidget *m_list;
};

// A popup window's first paint after it is shown, said once the event
// that painted it is done - its backing store flushed to the display.
class Painted : public QObject
{
protected:
    bool eventFilter(QObject *object, QEvent *event) override
    {
        auto *w = qobject_cast<QWidget *>(object);
        if (!w || !w->isWindow() || w->objectName().isEmpty())
            return false;
        const Qt::WindowType type = w->windowType();
        if (type != Qt::Popup && type != Qt::ToolTip)
            return false;
        if (event->type() == QEvent::Hide) {
            m_said.remove(w);
        } else if (event->type() == QEvent::Paint && !m_said.contains(w)) {
            m_said.insert(w);
            const QString name = w->objectName();
            QTimer::singleShot(0, [name] { say(QStringLiteral("painted: %1").arg(name)); });
        }
        return false;
    }

private:
    QSet<QWidget *> m_said;
};

} // namespace

int main(int argc, char **argv)
{
    QApplication app(argc, argv);
    QApplication::setApplicationName(QStringLiteral("qtdemo"));

    QWidget window;
    window.setWindowTitle(QStringLiteral("Qt on TheTaaJ"));
    auto *field = new QLineEdit;
    field->setPlaceholderText(QStringLiteral("Type, then Enter"));
    auto *list = new QListWidget;
    const char *rows[] = {"one",  "two", "three",  "four",     "five",     "six",     "seven",   "eight",
                          "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen"};
    for (const char *row : rows)
        list->addItem(QString::fromLatin1(row));
    auto *add = new QPushButton(QStringLiteral("Add"));
    auto *remove = new QPushButton(QStringLiteral("Remove"));
    auto *buttons = new QHBoxLayout;
    buttons->addWidget(add);
    buttons->addWidget(remove);
    auto *layout = new QVBoxLayout(&window);
    layout->addWidget(field);
    layout->addWidget(list);
    layout->addLayout(buttons);

    // The popups (qt-popup-2): a menu bar's File menu - Open first, for
    // the mouse; Recent, a submenu as addMenu makes it; More, a submenu
    // made as many programs do, a child of the window (so Qt gives it the
    // window as its transient parent, not the menu); Save. A colour list;
    // a tool tip and a dialog on keys.
    auto *bar = new QMenuBar;
    QMenu *file = bar->addMenu(QStringLiteral("&File"));
    file->setObjectName(QStringLiteral("file"));
    file->addAction(QStringLiteral("&Open"));
    QMenu *recent = file->addMenu(QStringLiteral("&Recent"));
    recent->setObjectName(QStringLiteral("recent"));
    for (const char *name : {"first", "second"})
        recent->addAction(QString::fromLatin1(name));
    auto *more = new QMenu(QStringLiteral("&More"), &window);
    more->setObjectName(QStringLiteral("more"));
    more->addAction(QStringLiteral("third"));
    file->addMenu(more);
    file->addAction(QStringLiteral("&Save"));
    layout->setMenuBar(bar);
    // (A submenu's choice is its parent menu's triggered too.)
    QObject::connect(file, &QMenu::triggered, [](QAction *action) {
        if (!action->menu())
            say(QStringLiteral("menu: %1").arg(action->text().remove(QLatin1Char('&'))));
    });
    QObject::connect(file, &QMenu::aboutToHide, [] { say(QStringLiteral("menu closed")); });
    auto *colours = new QComboBox;
    colours->addItems({QStringLiteral("red"), QStringLiteral("green"), QStringLiteral("blue")});
    buttons->addWidget(colours);
    colours->view()->window()->setObjectName(QStringLiteral("colours"));
    QObject::connect(colours, &QComboBox::currentTextChanged, [](const QString &text) { say(QStringLiteral("combo: %1").arg(text)); });
    auto *openList = new QShortcut(QKeySequence(Qt::Key_F5), &window);
    QObject::connect(openList, &QShortcut::activated, [colours] {
        colours->setFocus();
        colours->showPopup();
    });
    auto *tip = new QShortcut(QKeySequence(Qt::Key_F2), &window);
    QObject::connect(tip, &QShortcut::activated, [field] {
        QToolTip::showText(field->mapToGlobal(QPoint(20, field->height())), QStringLiteral("A tool tip from Qt"), field);
        say(QStringLiteral("tool tip shown"));
    });
    auto *dialog = new QDialog(&window);
    dialog->setWindowTitle(QStringLiteral("Qt dialog"));
    auto *dialogLayout = new QVBoxLayout(dialog);
    dialogLayout->addWidget(new QLabel(QStringLiteral("A dialog of qtdemo's window")));
    auto *ok = new QPushButton(QStringLiteral("OK"));
    dialogLayout->addWidget(ok);
    QObject::connect(ok, &QPushButton::clicked, dialog, &QDialog::accept);
    QObject::connect(dialog, &QDialog::finished, [] { say(QStringLiteral("dialog closed")); });
    auto *ask = new QShortcut(QKeySequence(Qt::Key_F3), &window);
    QObject::connect(ask, &QShortcut::activated, [dialog] {
        dialog->resize(260, 120);
        dialog->show();
        say(QStringLiteral("dialog %1x%2").arg(dialog->width()).arg(dialog->height()));
    });

    auto addRow = [&] {
        const QString text = field->text();
        if (text.isEmpty())
            return;
        list->addItem(text);
        field->clear();
        say(QStringLiteral("added: %1 (%2 items)").arg(text).arg(list->count()));
    };
    QObject::connect(field, &QLineEdit::returnPressed, addRow);
    QObject::connect(add, &QPushButton::clicked, addRow);
    QObject::connect(remove, &QPushButton::clicked, [&] { delete list->currentItem(); });
    QObject::connect(list->model(), &QAbstractItemModel::rowsAboutToBeRemoved, [&](const QModelIndex &, int first, int) {
        say(QStringLiteral("removed: %1 (%2 items)").arg(list->item(first)->text()).arg(list->count() - 1));
    });
    QObject::connect(list, &QListWidget::currentRowChanged, [&](int row) {
        if (row >= 0)
            say(QStringLiteral("selected: %1 %2").arg(row).arg(list->item(row)->text()));
    });
    Painted painted;
    app.installEventFilter(&painted);
    Watch watch(list);
    list->viewport()->installEventFilter(&watch);
    list->installEventFilter(&watch);

    window.resize(480, 360);
    window.show();
    field->setFocus();
    say(QStringLiteral("window %1x%2, platform %3, font %4")
            .arg(window.width())
            .arg(window.height())
            .arg(QGuiApplication::platformName())
            .arg(QFontInfo(window.font()).family()));
    int code = app.exec();
    say(QStringLiteral("closed"));
    return code;
}
