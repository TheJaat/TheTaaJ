// main.cpp - the TheTaaJ platform plugin's entry (ports/qt/qpa, qt-1):
// "taaj", Qt's default platform on TheTaaJ (build-qt.sh's
// QT_QPA_DEFAULT_PLATFORM). Linked into a program statically, with
// Q_IMPORT_PLUGIN(QTaajIntegrationPlugin).
#include "qtaaj.h"

#include <qpa/qplatformintegrationplugin.h>

QT_BEGIN_NAMESPACE

class QTaajIntegrationPlugin : public QPlatformIntegrationPlugin
{
    Q_OBJECT
    Q_PLUGIN_METADATA(IID QPlatformIntegrationFactoryInterface_iid FILE "taaj.json")
public:
    QPlatformIntegration *create(const QString &system, const QStringList &) override
    {
        if (system.compare(QLatin1String("taaj"), Qt::CaseInsensitive) == 0)
            return new QTaajIntegration;
        return nullptr;
    }
};

QT_END_NAMESPACE

#include "main.moc"
