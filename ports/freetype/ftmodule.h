/*
 * ftmodule.h - the FreeType modules TheTaaJ's build registers (ports/freetype,
 * webkit-1). tools/build-freetype.sh puts this file where FreeType's CMake
 * build finds it before the release's own include/freetype/config/ftmodule.h,
 * and installs it in its place.
 *
 * Kept: what WebKit and Fontconfig use for the formats a page or the system
 * can give - TrueType and OpenType (glyf, CFF and CFF2 outlines, WOFF and
 * WOFF2 through sfnt), their hinters, the anti-aliased and monochrome
 * rasterizers and OT-SVG glyphs (which Skia draws itself).
 *
 * Left out: the drivers for formats no web page may use and TheTaaJ does not
 * ship - Type 1, CID, Type 42, PFR, Windows FNT, PCF, BDF and Apple's HVF -
 * and the SDF renderers, which Skia does not call. FreeType tries every
 * registered driver on a font it is given, so a driver left out is a parser
 * a hostile web font can no longer reach. Their objects are still compiled
 * by the release's CMake files; nothing refers to them, so no program links
 * them.
 */

FT_USE_MODULE( FT_Module_Class, autofit_module_class )
FT_USE_MODULE( FT_Driver_ClassRec, tt_driver_class )
FT_USE_MODULE( FT_Driver_ClassRec, cff_driver_class )
FT_USE_MODULE( FT_Module_Class, psaux_module_class )
FT_USE_MODULE( FT_Module_Class, psnames_module_class )
FT_USE_MODULE( FT_Module_Class, pshinter_module_class )
FT_USE_MODULE( FT_Module_Class, sfnt_module_class )
FT_USE_MODULE( FT_Renderer_Class, ft_smooth_renderer_class )
FT_USE_MODULE( FT_Renderer_Class, ft_raster1_renderer_class )
FT_USE_MODULE( FT_Renderer_Class, ft_svg_renderer_class )

/* EOF */
