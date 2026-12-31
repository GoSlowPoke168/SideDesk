fn main() {
    embed_resource::compile("engine.rc", embed_resource::NONE).manifest_optional().unwrap();
}
