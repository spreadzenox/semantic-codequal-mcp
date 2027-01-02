//! Names that a program from outside looks for in a file that it is given: a
//! plugin says nothing of who calls it.
use sci_uast::Lang;

const PYTHON: &[(&str, &[&str])] = &[
    ("MkDocs", &["on_startup", "on_shutdown", "on_serve", "on_config", "on_pre_build", "on_files", "on_nav", "on_env", "on_post_build", "on_build_error", "on_pre_template", "on_template_context", "on_post_template", "on_pre_page", "on_page_read_source", "on_page_markdown", "on_page_content", "on_page_context", "on_post_page"]),
    ("IPython", &["load_ipython_extension", "unload_ipython_extension", "_load_jupyter_server_extension", "_jupyter_server_extension_points", "_jupyter_server_extension_paths", "_jupyter_labextension_paths", "_jupyter_nbextension_paths", "load_jupyter_server_extension"]),
    ("Gunicorn", &["on_starting", "on_reload", "when_ready", "pre_fork", "post_fork", "post_worker_init", "worker_int", "worker_abort", "pre_exec", "pre_request", "post_request", "child_exit", "worker_exit", "nworkers_changed", "on_exit", "ssl_context"]),
    ("Blender", &["bl_info", "register", "unregister"]),
    ("ComfyUI", &["NODE_CLASS_MAPPINGS", "NODE_DISPLAY_NAME_MAPPINGS", "WEB_DIRECTORY", "comfy_entrypoint"]),
    ("Sublime Text", &["plugin_loaded", "plugin_unloaded"]),
    ("QGIS", &["classFactory"]),
    ("Home Assistant", &["PLATFORMS", "CONFIG_SCHEMA", "PLATFORM_SCHEMA", "setup_platform", "setup_scanner", "SCAN_INTERVAL", "PARALLEL_UPDATES"]),
    ("a tool of commands", &["cli", "app_factory", "create_app", "get_application", "autodiscover_tasks", "init_app"]),
    ("the build", &["build_wheel", "build_sdist", "build_editable", "get_requires_for_build_wheel", "get_requires_for_build_sdist", "get_requires_for_build_editable", "prepare_metadata_for_build_wheel", "prepare_metadata_for_build_editable", "pdm_build_initialize", "pdm_build_update_files", "get_version"]),
];

const SCRIPT: &[(&str, &[&str])] = &[
    ("an editor", &["activate", "deactivate"]),
    ("k6", &["handleSummary"]),
    ("Google Apps Script", &["doGet", "doPost", "onOpen", "onEdit", "onInstall", "onFormSubmit", "onSelectionChange", "onHomepage"]),
    ("the router", &["generateMetadata", "generateStaticParams", "generateViewport", "getServerSideProps", "getStaticProps", "getStaticPaths", "getInitialProps", "getLoadContext", "clientLoader", "clientAction", "shouldRevalidate", "HydrateFallback", "ErrorBoundary", "prerender"]),
    ("the runner of tests", &["globalSetup", "globalTeardown"]),
    ("Plasmo", &["getInlineAnchor", "getInlineAnchorList", "getOverlayAnchor", "getOverlayAnchorList", "getRootContainer", "getShadowHostId", "mountShadowHost", "watchOverlayAnchor"]),
    ("Gatsby", &["createPages", "createSchemaCustomization", "onCreateNode", "onCreateWebpackConfig", "sourceNodes", "createResolvers", "onRenderBody", "wrapPageElement", "wrapRootElement"]),
];

/// Who asks for this name, if anybody is known to.
pub fn asks(lang: Lang, name: &str) -> Option<&'static str> {
    let list = match lang {
        Lang::Python if name.starts_with("pytest_") => return Some("pytest"),
        Lang::Python => PYTHON,
        Lang::JavaScript | Lang::TypeScript => SCRIPT,
        _ => return None,
    };
    list.iter().find(|(_, names)| names.contains(&name)).map(|(who, _)| *who)
}
