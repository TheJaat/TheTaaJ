# TheTaaJ's half of the Qt port (ports/qt, qt-1): the platform plugin
# (qpa/) and the widgets demo (demo/), built against the installed static
# qtbase by tools/build-qt.sh's step 4, with the same toolchain file.
cmake_minimum_required(VERSION 3.22)
project(qt-taaj LANGUAGES CXX)

find_package(Qt6 6.8 REQUIRED COMPONENTS Core Gui Widgets)
qt_standard_project_setup()

qt_add_plugin(QTaajIntegrationPlugin STATIC
    CLASS_NAME QTaajIntegrationPlugin
    PLUGIN_TYPE platforms
    qpa/main.cpp qpa/qtaaj.cpp qpa/qtaaj.h qpa/taajlogic.cpp qpa/taajlogic.h)
target_link_libraries(QTaajIntegrationPlugin PRIVATE Qt6::Core Qt6::CorePrivate Qt6::Gui Qt6::GuiPrivate)

qt_add_executable(qtdemo demo/qtdemo.cpp)
target_link_libraries(qtdemo PRIVATE Qt6::Widgets QTaajIntegrationPlugin)
