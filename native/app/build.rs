//! Packs the style sheet and the icons into the program, so it runs from any folder.

fn main() {
    glib_build_tools::compile_resources(&["data", "../data"], "data/blockwright.gresource.xml", "blockwright.gresource");
}
