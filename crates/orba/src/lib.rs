//! Orba: a framework for building AI desktop apps on GPUI Kit.
//!
//! An app is a [`Orba`] builder plus a set of [`Plugin`]s. Plugins contribute
//! chat models, tools and commands to a shared [`Registry`]; shells such as
//! [`chat::ChatShell`] read from it.

pub mod app;
pub mod chat;
pub mod density;
pub mod dialog;
pub mod files;
pub mod format;
pub mod locale;
pub mod look;
pub mod memory;
pub mod scale;
pub mod task;
pub mod grid;
pub mod icons;
pub mod launch;
#[cfg(feature = "tray")]
pub mod tray;
#[cfg(feature = "updates")]
pub mod update;
pub mod logs;
pub mod models;
pub mod notify;
pub mod settings;
pub mod shell;
pub mod tauri;
pub mod theme;
pub mod ui;
mod plugin;

#[cfg(feature = "agents")]
pub use orba_acp as acp;
pub use orba_ai as ai;
pub use orba_data as data;
pub use orba_db as db;
#[cfg(feature = "mcp")]
pub use orba_mcp as mcp;
pub use orba_net as net;
#[cfg(feature = "retrieval")]
pub use orba_retrieval as retrieval;
#[cfg(feature = "sync")]
pub use orba_sync as sync;
#[cfg(feature = "terminal")]
pub use orba_term as term;
pub use gpui_kit as kit;
pub use plugin::{Command, MenuCommand, Plugin, Registry};

use gpui_kit::{AppContext, Context, Render, SharedString, TitlebarOptions, Window, WindowOptions};

/// Application builder: collects plugins, then opens the main window.
pub struct Orba {
    title: SharedString,
    plugins: Vec<Box<dyn Plugin>>,
    chat_history: Option<orba_data::ChatStore>,
    settings: Option<orba_data::Settings>,
    secrets: Option<std::sync::Arc<dyn orba_data::SecretStore>>,
    themes: Vec<String>,
    /// The themes folder: `None` for the shared one, `Some(None)` for none.
    themes_folder: Option<Option<std::path::PathBuf>>,
    default_themes: Vec<String>,
    icons: icons::IconSet,
    menus: Option<Vec<gpui_kit::Menu>>,
    version: Option<SharedString>,
    density: Option<density::Density>,
    translations: Vec<(String, String)>,
    language: Option<String>,
    look: Option<look::Look>,
    menu_builder: Option<app::BuildMenus>,
    keep_running: bool,
    single_instance: Option<String>,
    on_launch: Option<std::rc::Rc<dyn Fn(&launch::Launch, &mut gpui_kit::App)>>,
}

impl Orba {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self { title: title.into(), plugins: Vec::new(), chat_history: None, settings: None, secrets: None, themes: Vec::new(), themes_folder: None, default_themes: Vec::new(), icons: icons::IconSet::new(), menus: None, version: None, density: None, translations: Vec::new(), language: None, look: None, menu_builder: None, keep_running: false, single_instance: None, on_launch: None }
    }

    /// Adds a plugin. Plugins register in the order they are added.
    pub fn plugin(mut self, plugin: impl Plugin) -> Self {
        self.plugins.push(Box::new(plugin));
        self
    }

    /// Saves conversations to `store`. Chat shells created with
    /// [`chat::ChatShell::new`] reload the most recent one on launch.
    pub fn chat_history(mut self, store: orba_data::ChatStore) -> Self {
        self.chat_history = Some(store);
        self
    }

    /// Adds themes of the app's own, as JSON. See [`theme`] for the format.
    /// They appear in the settings page for the user to choose from.
    pub fn themes(mut self, json: impl Into<String>) -> Self {
        self.themes.push(json.into());
        self
    }

    /// Where the app finds the user's themes, instead of the folder every
    /// Orba app shares ([`theme::shared_folder`]): for an app whose themes
    /// should be its own.
    pub fn themes_folder(mut self, folder: impl Into<std::path::PathBuf>) -> Self {
        self.themes_folder = Some(Some(folder.into()));
        self
    }

    /// Reads no themes folder: only GPUI Kit's themes and the app's own
    /// are offered, and the theme editor cannot save.
    pub fn no_themes_folder(mut self) -> Self {
        self.themes_folder = Some(None);
        self
    }

    /// The themes the app starts in, by name: one for light mode and one
    /// for dark, from those added with [`Self::themes`]. The user can still
    /// choose others in the settings page, and their choice is kept.
    pub fn default_themes(mut self, light: &str, dark: &str) -> Self {
        self.default_themes = vec![light.to_owned(), dark.to_owned()];
        self
    }

    /// Adds icons of the app's own. See [`icons`]. Every Lucide icon is
    /// available without this.
    pub fn icons(mut self, icons: icons::IconSet) -> Self {
        self.icons = std::mem::take(&mut self.icons).with(icons);
        self
    }

    /// How much room the app's lists, trees and tables start with. The user
    /// can change it on the settings page. See [`density`].
    pub fn density(mut self, density: density::Density) -> Self {
        self.density = Some(density);
        self
    }

    /// The app's version, shown in its About window. Pass
    /// `env!("CARGO_PKG_VERSION")` to use the one in `Cargo.toml`.
    pub fn version(mut self, version: impl Into<SharedString>) -> Self {
        self.version = Some(version.into());
        self
    }

    /// Replaces the menu bar. Start from [`app::default_menus`] and add
    /// the app's own menus, to keep the standard ones every app has.
    pub fn menus(mut self, menus: Vec<gpui_kit::Menu>) -> Self {
        self.menus = Some(menus);
        self
    }

    /// Like [`Self::menus`], but built again whenever the language changes,
    /// so menus whose names come from [`locale::t`] follow it.
    pub fn menus_with(mut self, build: impl Fn(&gpui_kit::App) -> Vec<gpui_kit::Menu> + 'static) -> Self {
        self.menu_builder = Some(std::rc::Rc::new(build));
        self
    }

    /// Offers the app in another language, and gives its strings: a TOML
    /// file of keys and text (see [`locale`]). Call it for English too, to
    /// add the app's own English strings. Orba's own text is already
    /// translated into the languages in [`locale::BUILT_IN`].
    ///
    /// With more than one language the app starts in the system's, if it
    /// has it, and the settings page lets the user choose.
    pub fn translations(mut self, language: impl Into<String>, strings: impl Into<String>) -> Self {
        self.translations.push((language.into(), strings.into()));
        self
    }

    /// The measurements of Orba's own parts that a theme does not hold:
    /// the sidebar's width, how wide tabs grow, the tool-window strips.
    /// See [`look`].
    pub fn look(mut self, look: look::Look) -> Self {
        self.look = Some(look);
        self
    }

    /// The language to start in, instead of the system's, until the user
    /// chooses one on the settings page.
    pub fn language(mut self, language: impl Into<String>) -> Self {
        self.language = Some(language.into());
        self
    }

    /// Lets the app go on running after its last window closes, as a
    /// background or menu-bar app does. It then ends only when told to,
    /// from the Quit menu item or by calling `cx.quit()`.
    pub fn keep_running(mut self) -> Self {
        self.keep_running = true;
        self
    }

    /// Gives the app a place for its preferences. With this and
    /// [`Self::secrets`], the user picks a model provider and enters its key
    /// in the app's settings page, and no server or environment variable
    /// is needed.
    pub fn settings(mut self, settings: orba_data::Settings) -> Self {
        self.settings = Some(settings);
        self
    }

    /// Where credentials are kept: normally a
    /// [`Keychain`](orba_data::Keychain) named after the app.
    pub fn secrets(mut self, secrets: impl orba_data::SecretStore) -> Self {
        self.secrets = Some(std::sync::Arc::new(secrets));
        self
    }

    /// Sets up everything an app needs to run on its own machine with no
    /// server: one database in the user's app-data folder holding settings
    /// and chat history, and the system keychain for credentials.
    /// `app_name` names both the folder and the keychain entries.
    pub fn local_data(self, app_name: &str) -> anyhow::Result<Self> {
        let stores = LocalStores::open(app_name)?;
        Ok(self.secrets(stores.secrets).settings(stores.settings).chat_history(stores.chats))
    }

    /// One copy of the app at a time: launching it again (from the Dock, a
    /// link, or `myapp open …` on the command line) brings the running copy
    /// forward and hands it the new launch's arguments ([`Orba::on_launch`]).
    /// `id` names the app to the system: its bundle identifier.
    pub fn single_instance(mut self, id: impl Into<String>) -> Self {
        self.single_instance = Some(id.into());
        self
    }

    /// Called with each [`launch::Launch`]: the first (this process's
    /// command line, once the window is open), each later launch handed
    /// over by [`Orba::single_instance`], and each link the system asks the
    /// app to open.
    pub fn on_launch(mut self, f: impl Fn(&launch::Launch, &mut gpui_kit::App) + 'static) -> Self {
        self.on_launch = Some(std::rc::Rc::new(f));
        self
    }

    /// Starts the app and opens one window showing the view `build` returns.
    pub fn run<V, F>(self, build: F)
    where
        V: Render + 'static,
        F: FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    {
        let Self { title, plugins, chat_history, settings, secrets, themes, themes_folder, default_themes, icons, menus, version, density, translations, language, look, menu_builder, keep_running, single_instance, on_launch } = self;
        // Another copy already running takes this launch, and this one ends.
        let args: Vec<String> = std::env::args().skip(1).collect();
        let listener = match single_instance.as_deref().map(|id| launch::claim(id, &args)) {
            Some(launch::Claim::Forwarded) => std::process::exit(0),
            Some(launch::Claim::First(listener)) => Some(listener),
            None => None,
        };
        let (launches, mut arrived) = futures::channel::mpsc::unbounded::<launch::Launch>();
        let application = gpui_kit::application().with_assets(icons::OrbaAssets { icons });
        {
            let launches = launches.clone();
            application.on_open_urls(move |urls| {
                let _ = launches.unbounded_send(launch::Launch { args: Vec::new(), urls, first: false });
            });
        }
        application
            .run(move |cx| {
                gpui_kit::init(cx);
                // GPUI Kit's own themes, read whole whatever it was built with.
                theme::init(cx);
                for json in &themes {
                    if let Err(error) = theme::register(json, cx) {
                        eprintln!("orba: a theme was not loaded: {error:#}");
                    }
                }
                // The app's own look, until the user's saved choice (applied
                // below) says otherwise.
                for name in &default_themes {
                    if let Err(error) = theme::use_default(name, cx) {
                        eprintln!("orba: the default theme was not used: {error:#}");
                    }
                }

                // The user's themes, shared with every Orba app unless the
                // app keeps its own; read before the saved choice is applied.
                if let Some(folder) = themes_folder.unwrap_or_else(theme::shared_folder) {
                    theme::use_folder(folder, cx);
                }

                let mut registry = Registry::default();
                for plugin in &plugins {
                    registry.begin(plugin.id());
                    plugin.register(&mut registry);
                }
                // Child MCP servers must be stopped explicitly: nothing is
                // dropped when the process exits.
                #[cfg(feature = "mcp")]
                {
                    let servers = registry.mcp_servers().to_vec();
                    cx.on_app_quit(move |_| {
                        let servers = servers.clone();
                        async move {
                            for server in &servers {
                                server.shutdown().await;
                            }
                        }
                    })
                    .detach();
                }
                app::init(cx);
                grid::init(cx);
                memory::init(cx);
                // Text and icons at the size the user chose, or the system asks for.
                scale::init(cx);
                cx.set_global(app::AppInfo { name: title.clone(), version: version.clone() });
                if let Some(density) = density {
                    cx.set_global(density::DefaultDensity(density));
                }
                if let Some(look) = look {
                    cx.set_global(look);
                }
                for (language, strings) in &translations {
                    if let Err(error) = locale::add(language, strings) {
                        eprintln!("orba: {error:#}");
                    }
                }
                // Known before the menus are built, as commands go into them.
                cx.set_global(registry);
                app::bind_commands(cx);
                // A fixed list of menus is set once; menus that are built
                // are built again by `locale` each time the language is set.
                match (menu_builder, menus) {
                    (Some(build), _) => cx.set_global(app::Menus(build)),
                    (None, Some(menus)) => cx.set_menus(menus),
                    (None, None) => {
                        let title = title.clone();
                        cx.set_global(app::Menus(std::rc::Rc::new(move |cx| app::with_commands(app::default_menus(title.clone()), cx))));
                    }
                }
                locale::start(language, cx);
                // Closing the last window ends the app, unless it was asked to stay.
                cx.on_window_closed(move |cx, _| {
                    if cx.windows().is_empty() && !keep_running {
                        cx.quit();
                    }
                })
                .detach();
                if let Some(store) = chat_history {
                    cx.set_global(chat::ChatHistory(store));
                }
                if let Some(secrets) = secrets {
                    cx.set_global(models::AppSecrets(secrets));
                }
                if let Some(settings) = settings {
                    cx.set_global(models::AppSettings(settings));
                    settings::apply_saved(cx);
                }
                for plugin in &plugins {
                    plugin.activate(cx);
                }

                let options = WindowOptions {
                    titlebar: Some(TitlebarOptions { title: Some(title), ..Default::default() }),
                    // Where the window was last time, if it was anywhere.
                    window_bounds: memory::window_bounds(cx),
                    ..Default::default()
                };
                let (window, _) = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| build(window, cx)))
                    .expect("failed to open window");
                // Light or dark as the system is, unless the user fixed one.
                let _ = window.update(cx, |_, window, cx| {
                    theme::follow_system(window, cx);
                    memory::watch_window(window, cx);
                });
                cx.activate(true);
                // Launches: this one, those handed over later, links opened.
                if let Some(listener) = listener {
                    let launches = launches.clone();
                    listener.serve(move |args| {
                        let _ = launches.unbounded_send(launch::Launch::from_args(args, false));
                    });
                }
                let _ = launches.unbounded_send(launch::Launch::from_args(args, true));
                cx.spawn(async move |cx| {
                    use futures::StreamExt as _;
                    while let Some(launch) = arrived.next().await {
                        cx.update(|cx| {
                            if !launch.first {
                                cx.activate(true);
                            }
                            if let Some(f) = &on_launch {
                                f(&launch, cx);
                            }
                        });
                    }
                })
                .detach();
            });
    }
}

/// Shorthand for an app with no plugins.
pub fn run<V, F>(build: F)
where
    V: Render + 'static,
    F: FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
{
    Orba::new("Orba").run(build)
}

/// The guides in `docs/`, here so that the code in them is compiled with
/// the tests and cannot drift from the framework. They use every part of
/// Orba, so they are compiled with `--all-features`, as CI and the release
/// script do.
#[cfg(all(doctest, feature = "full"))]
mod guides {
    macro_rules! guide {
        ($name:ident, $path:literal) => {
            #[doc = include_str!(concat!("../../../docs/", $path))]
            #[allow(dead_code)]
            pub struct $name;
        };
    }
    // The repository's front page shows an app too.
    guide!(Readme, "../README.md");
    // So does the front page of the website.
    guide!(SiteHome, "../site/home.md");
    guide!(GettingStarted, "getting-started.md");
    guide!(Views, "views.md");
    guide!(AppShellGuide, "app-shell.md");
    guide!(DataGridGuide, "data-grid.md");
    guide!(Assistant, "assistant.md");
    guide!(AgentsAndMcp, "agents-and-mcp.md");
    guide!(Data, "data.md");
    guide!(Testing, "testing.md");
    guide!(Packaging, "packaging.md");
    guide!(Design, "design.md");
    guide!(SettingsGuide, "settings.md");
    guide!(Localization, "localization.md");
    guide!(ThemesGuide, "themes.md");
    // The skills an AI coding agent is given show code too.
    guide!(SkillApp, "../.claude/skills/orba-app/SKILL.md");
    guide!(SkillViews, "../.claude/skills/orba-views/SKILL.md");
    guide!(SkillDataGrid, "../.claude/skills/orba-data-grid/SKILL.md");
    guide!(SkillAssistant, "../.claude/skills/orba-assistant/SKILL.md");
    guide!(SkillData, "../.claude/skills/orba-data/SKILL.md");
    guide!(SkillTesting, "../.claude/skills/orba-testing/SKILL.md");
    guide!(SkillDesign, "../.claude/skills/orba-design/SKILL.md");
}

/// What [`Orba::local_data`] keeps for an app, opened without starting it: for a command-line
/// mode that reads what the user set in the app (`Setting::read(&stores.settings)`).
pub struct LocalStores {
    pub settings: orba_data::Settings,
    pub secrets: orba_data::Keychain,
    pub chats: orba_data::ChatStore,
}

impl LocalStores {
    pub fn open(app_name: &str) -> anyhow::Result<Self> {
        let folder = orba_data::app_data_dir(app_name)?;
        let secrets = orba_data::Keychain::new(app_name);
        // With SQLite, one database holds both, as it always has, so apps
        // that turn it on keep what their users saved.
        #[cfg(feature = "sqlite")]
        {
            let db = orba_data::Database::open(folder.join("app.db"))?;
            Ok(Self { settings: orba_data::Settings::new(db.clone())?, secrets, chats: orba_data::ChatStore::new(db)? })
        }
        #[cfg(not(feature = "sqlite"))]
        {
            Ok(Self { settings: orba_data::Settings::open(folder.join("settings.json"))?, secrets, chats: orba_data::ChatStore::open(folder.join("chats"))? })
        }
    }
}
