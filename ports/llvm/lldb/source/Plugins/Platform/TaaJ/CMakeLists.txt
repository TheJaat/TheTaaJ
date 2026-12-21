add_lldb_library(lldbPluginPlatformTaaJ PLUGIN
  PlatformTaaJ.cpp

   LINK_LIBS
    lldbBreakpoint
    lldbCore
    lldbHost
    lldbTarget
    lldbPluginPlatformPOSIX
  )
