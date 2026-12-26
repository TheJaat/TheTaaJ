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
// It starts with sixteen rows, "one" to "sixteen", so that the middle of
// the window - where the pointer starts, in qt-test.sh - is on a row.
#include <QtCore/QtPlugin>
#include <QtGui/QFontInfo>
#include <QtGui/QGuiApplication>
#include <QtGui/QKeyEvent>
#include <QtGui/QMouseEvent>
#include <QtGui/QWheelEvent>
#include <QtWidgets/QApplication>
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
