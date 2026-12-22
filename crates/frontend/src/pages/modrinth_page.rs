use std::{
    collections::BTreeSet,
    ops::Range,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

use bridge::{
    install::{ContentDownload, ContentInstall, ContentInstallFile, InstallTarget},
    instance::{ContentFolder, ContentUpdateStatus, InstanceContentID, InstanceID},
    message::MessageToBackend,
    meta::MetadataRequest,
    modal_action::ModalAction,
};
use enumset::EnumSet;
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, Icon, Selectable, WindowExt,
    button::{Button, ButtonGroup, ButtonVariant, ButtonVariants},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    notification::NotificationType,
    scroll::{ScrollableElement, Scrollbar},
    skeleton::Skeleton,
    v_flex,
};
use rustc_hash::FxHashMap;
use schema::{
    content::{ContentInstallReason, ContentSource},
    loader::Loader,
    modrinth::{
        ModrinthHit, ModrinthProjectType, ModrinthSearchIndex, ModrinthSearchRequest, ModrinthSearchResult,
        ModrinthSideRequirement,
    },
};
use strum::IntoEnumIterator;
use ustr::Ustr;

use crate::{
    component::error_alert::ErrorAlert,
    entity::{
        DataEntities,
        instance::ContentStates,
        metadata::{AsMetadataResult, FrontendMetadata, FrontendMetadataResult},
    },
    format_downloads,
    icon::PandoraIcon,
    interface_config::InterfaceConfig,
    pages::page::Page,
    ui,
};

pub struct ModrinthSearchPage {
    data: DataEntities,
    hits: Vec<ModrinthHit>,
    install_for: Option<InstanceID>,
    filter_version: Option<Ustr>,
    loading: Option<Subscription>,
    pending_reload: bool,
    pending_clear: bool,
    total_hits: usize,
    search_state: Entity<InputState>,
    _search_input_subscription: Subscription,
    _delayed_clear_task: Task<()>,
    _meta_reload_task: Task<()>,
    filter_loaders: EnumSet<Loader>,
    filter_categories: BTreeSet<&'static str>,
    sort_option: ModrinthSearchIndex,
    show_categories: Arc<AtomicBool>,
    show_sort_options: Arc<AtomicBool>,
    can_install_latest: bool,
    specific_installed_content_by_project: enum_map::EnumMap<ContentFolder, FxHashMap<Arc<str>, Vec<InstalledContent>>>,
    all_installed_content_by_project: FxHashMap<Arc<str>, Vec<InstalledContent>>,
    last_search: Arc<str>,
    scroll_handle: UniformListScrollHandle,
    search_error: Option<SharedString>,
    image_cache: Entity<RetainAllImageCache>,
    content_states: Option<ContentStates>,
}

#[derive(Clone, Copy)]
pub struct InstalledContent {
    pub content_id: InstanceContentID,
    pub status: ContentUpdateStatus,
}

pub fn get_primary_action(
    can_install_latest: bool,
    installed_content: Option<&Vec<InstalledContent>>,
    cx: &App,
) -> PrimaryAction {
    let install_latest = can_install_latest && InterfaceConfig::get(cx).content_install_latest;

    if let Some(installed_content) = installed_content
        && !installed_content.is_empty()
    {
        if !install_latest {
            return PrimaryAction::Reinstall;
        }

        let mut action = PrimaryAction::CheckForUpdates;
        for installed in installed_content {
            match installed.status {
                ContentUpdateStatus::Unknown => {},
                ContentUpdateStatus::AlreadyUpToDate => {
                    if !matches!(action, PrimaryAction::Update(..)) {
                        action = PrimaryAction::UpToDate;
                    }
                },
                ContentUpdateStatus::Modrinth => {
                    if let PrimaryAction::Update(vec) = &mut action {
                        vec.push(installed.content_id);
                    } else {
                        action = PrimaryAction::Update(vec![installed.content_id]);
                    }
                },
                _ => {
                    if action == PrimaryAction::CheckForUpdates {
                        action = PrimaryAction::ErrorCheckingForUpdates;
                    }
                },
            };
        }
        return action;
    }

    if install_latest {
        PrimaryAction::InstallLatest
    } else {
        PrimaryAction::Install
    }
}

pub fn env_display(
    client_side: ModrinthSideRequirement,
    server_side: ModrinthSideRequirement,
) -> (PandoraIcon, SharedString) {
    match (client_side, server_side) {
        (ModrinthSideRequirement::Required, ModrinthSideRequirement::Required) => {
            (PandoraIcon::Globe, t::modrinth::environment::client_and_server().into())
        },
        (ModrinthSideRequirement::Required, ModrinthSideRequirement::Unsupported) => {
            (PandoraIcon::Computer, t::modrinth::environment::client_only().into())
        },
        (ModrinthSideRequirement::Required, ModrinthSideRequirement::Optional) => {
            (PandoraIcon::Computer, t::modrinth::environment::client_only_server_optional().into())
        },
        (ModrinthSideRequirement::Unsupported, ModrinthSideRequirement::Required) => {
            (PandoraIcon::Router, t::modrinth::environment::server_only().into())
        },
        (ModrinthSideRequirement::Optional, ModrinthSideRequirement::Required) => {
            (PandoraIcon::Router, t::modrinth::environment::server_only_client_optional().into())
        },
        (ModrinthSideRequirement::Optional, ModrinthSideRequirement::Optional) => {
            (PandoraIcon::Globe, t::modrinth::environment::client_or_server().into())
        },
        _ => (PandoraIcon::Cpu, t::modrinth::environment::unknown_environment().into()),
    }
}

impl ModrinthSearchPage {
    pub fn new(
        install_for: Option<InstanceID>,
        data: &DataEntities,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_state = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t::instance::content::search::mod_())
                .clean_on_escape()
        });

        let mut can_install_latest = false;
        let mut specific_installed_content_by_project: enum_map::EnumMap<
            ContentFolder,
            FxHashMap<Arc<str>, Vec<InstalledContent>>,
        > = Default::default();
        let mut all_installed_content_by_project: FxHashMap<Arc<str>, Vec<InstalledContent>> = FxHashMap::default();
        let mut filter_version = None;

        let mut content_states = None;
        if let Some(install_for) = install_for {
            if let Some(entry) = data.instances.read(cx).entries.get(&install_for) {
                let instance = entry.read(cx);
                content_states = Some(instance.content_states.clone());
                let instance_content = instance.content.clone();
                let loader = instance.configuration.loader;
                let minecraft_version = instance.configuration.minecraft_version;
                can_install_latest = loader != Loader::Vanilla;
                filter_version = Some(minecraft_version);

                for content_folder in ContentFolder::iter() {
                    let mut specific_installed_content: FxHashMap<Arc<str>, Vec<InstalledContent>> =
                        FxHashMap::default();

                    if let Some(content) = instance_content[content_folder].read(cx) {
                        for summary in content.iter() {
                            let ContentSource::ModrinthProject { project_id } = &summary.content_source else {
                                continue;
                            };

                            let installed_content = InstalledContent {
                                content_id: summary.id,
                                status: summary.update.status_if_matches(loader, minecraft_version.as_str()),
                            };

                            let installed = all_installed_content_by_project.entry(project_id.clone()).or_default();
                            installed.push(installed_content);

                            let installed = specific_installed_content.entry(project_id.clone()).or_default();
                            installed.push(installed_content);
                        }
                    }

                    specific_installed_content_by_project[content_folder] = specific_installed_content;

                    let content = instance_content[content_folder].clone();
                    cx.observe(&content, move |page, entity, cx| {
                        let specific = &mut page.specific_installed_content_by_project[content_folder];

                        specific.clear();

                        if let Some(content) = entity.read(cx) {
                            for summary in content.iter() {
                                let ContentSource::ModrinthProject { project_id } = &summary.content_source else {
                                    continue;
                                };

                                let installed = specific.entry(project_id.clone()).or_default();
                                installed.push(InstalledContent {
                                    content_id: summary.id,
                                    status: summary.update.status_if_matches(loader, minecraft_version.as_str()),
                                })
                            }
                        }

                        page.all_installed_content_by_project.clear();
                        for content_folder in ContentFolder::iter() {
                            for (key, value) in &page.specific_installed_content_by_project[content_folder] {
                                let installed = page.all_installed_content_by_project.entry(key.clone()).or_default();
                                installed.extend_from_slice(value.as_slice());
                            }
                        }
                    })
                    .detach();
                }
            }
        }

        let _search_input_subscription = cx.subscribe_in(&search_state, window, Self::on_search_input_event);

        let mut page = Self {
            data: data.clone(),
            hits: Vec::new(),
            install_for,
            filter_version,
            loading: None,
            pending_reload: false,
            pending_clear: false,
            total_hits: 1,
            search_state,
            _search_input_subscription,
            _delayed_clear_task: Task::ready(()),
            _meta_reload_task: Task::ready(()),
            filter_loaders: Default::default(),
            filter_categories: Default::default(),
            sort_option: ModrinthSearchIndex::default(),
            show_categories: Arc::new(AtomicBool::new(false)),
            show_sort_options: Arc::new(AtomicBool::new(false)),
            can_install_latest,
            specific_installed_content_by_project,
            all_installed_content_by_project,
            last_search: Arc::from(""),
            scroll_handle: UniformListScrollHandle::new(),
            search_error: None,
            image_cache: RetainAllImageCache::new(cx),
            content_states,
        };
        page.load_more(cx);
        page
    }

    fn on_search_input_event(
        &mut self,
        state: &Entity<InputState>,
        event: &InputEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let InputEvent::Change = event else {
            return;
        };

        let search = state.read(cx).text().to_string();
        let search = search.trim();

        if &*self.last_search == search {
            return;
        }

        let search: Arc<str> = Arc::from(search);
        self.last_search = search.clone();
        self.reload(cx);
    }

    fn set_project_type(&mut self, project_type: ModrinthProjectType, window: &mut Window, cx: &mut Context<Self>) {
        if InterfaceConfig::get(cx).modrinth_page_project_type == project_type {
            return;
        }
        InterfaceConfig::get_mut(cx).modrinth_page_project_type = project_type;
        self.filter_categories.clear();
        self.search_state.update(cx, |state, cx| {
            let placeholder = match project_type {
                ModrinthProjectType::Mod => t::instance::content::search::mod_(),
                ModrinthProjectType::Modpack => t::instance::content::search::modpack(),
                ModrinthProjectType::Resourcepack => t::instance::content::search::resourcepack(),
                ModrinthProjectType::Shader => t::instance::content::search::shader(),
                ModrinthProjectType::Other => t::common::search(),
            };
            state.set_placeholder(placeholder, window, cx)
        });
        self.reload(cx);
    }

    fn set_filter_loaders(&mut self, loaders: EnumSet<Loader>, _window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_loaders == loaders {
            return;
        }
        self.filter_loaders = loaders;
        self.reload(cx);
    }

    fn set_filter_categories(
        &mut self,
        categories: BTreeSet<&'static str>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.filter_categories == categories {
            return;
        }
        self.filter_categories = categories;
        self.reload(cx);
    }

    fn set_sort_option(&mut self, sort_option: ModrinthSearchIndex, _window: &mut Window, cx: &mut Context<Self>) {
        if self.sort_option == sort_option {
            return;
        }
        self.sort_option = sort_option;
        self.reload(cx);
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if self.loading.is_some() {
            self.pending_reload = true;
            return;
        }

        self.pending_clear = true;
        self.loading = None;

        self._delayed_clear_task = cx.spawn(async |page, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let _ = page.update(cx, |page, cx| {
                if page.pending_clear {
                    page.pending_clear = false;
                    page.hits.clear();
                    page.total_hits = 1;
                    cx.notify();
                }
            });
        });

        self.load_more(cx);
    }

    fn load_more(&mut self, cx: &mut Context<Self>) {
        if self.loading.is_some() {
            return;
        }
        self.pending_reload = false;
        self.search_error = None;
        self._meta_reload_task = Task::ready(());

        let query = if self.last_search.is_empty() {
            None
        } else {
            Some(self.last_search.clone())
        };

        let config = InterfaceConfig::get(cx);
        let filter_project_type = config.modrinth_page_project_type;
        let modrinth_filter_version = config.content_filter_version;

        let project_type = match filter_project_type {
            ModrinthProjectType::Mod | ModrinthProjectType::Other => "mod",
            ModrinthProjectType::Modpack => "modpack",
            ModrinthProjectType::Resourcepack => "resourcepack",
            ModrinthProjectType::Shader => "shader",
        };

        let offset = if self.pending_clear { 0 } else { self.hits.len() };

        let mut facets = format!("[[\"project_type={}\"]", project_type);

        let is_mod =
            filter_project_type == ModrinthProjectType::Mod || filter_project_type == ModrinthProjectType::Modpack;
        if is_mod
            && let Some(filter_version) = self.filter_version
            && modrinth_filter_version
        {
            facets.push_str(",[\"versions=");
            facets.push_str(&filter_version);
            facets.push_str("\"]");
        }

        if !self.filter_loaders.is_empty() && is_mod {
            facets.push_str(",[");

            let mut first = true;
            for loader in self.filter_loaders {
                if first {
                    first = false;
                } else {
                    facets.push(',');
                }
                facets.push_str("\"categories:");
                facets.push_str(loader.as_modrinth_loader().id());
                facets.push('"');
            }
            facets.push(']');
        }

        if !self.filter_categories.is_empty() {
            facets.push_str(",[");

            let mut first = true;
            for category in &self.filter_categories {
                if first {
                    first = false;
                } else {
                    facets.push(',');
                }
                facets.push_str("\"categories:");
                facets.push_str(*category);
                facets.push('"');
            }
            facets.push(']');
        }

        facets.push(']');

        let request = ModrinthSearchRequest {
            query,
            facets: Some(facets.into()),
            index: self.sort_option,
            offset,
            limit: 20,
        };

        let data = FrontendMetadata::request(&self.data.metadata, MetadataRequest::ModrinthSearch(request), cx);

        let result: FrontendMetadataResult<ModrinthSearchResult> = data.read(cx).result();
        match result {
            FrontendMetadataResult::Loading => {
                let subscription = cx.observe(&data, |page, data, cx| {
                    let result: FrontendMetadataResult<ModrinthSearchResult> = data.read(cx).result();
                    match result {
                        FrontendMetadataResult::Loading => {},
                        FrontendMetadataResult::Loaded(result) => {
                            if !page.pending_reload {
                                page.apply_search_data(result);
                            }
                            page.loading = None;
                            cx.notify();
                        },
                        FrontendMetadataResult::Error(shared_string, alive) => {
                            page.search_error = Some(shared_string);
                            page.loading = None;

                            if let Some(alive) = alive {
                                page._meta_reload_task = cx.spawn(async move |page, cx| {
                                    alive.await_notification().await;
                                    let _ = page.update(cx, |page, cx| {
                                        page.load_more(cx);
                                        cx.notify();
                                    });
                                });
                            }

                            cx.notify();
                        },
                    }
                    if page.pending_reload {
                        page.reload(cx);
                    }
                });
                self.loading = Some(subscription);
            },
            FrontendMetadataResult::Loaded(result) => {
                self.apply_search_data(result);
            },
            FrontendMetadataResult::Error(shared_string, alive) => {
                self.search_error = Some(shared_string);
                self.loading = None;

                if let Some(alive) = alive {
                    self._meta_reload_task = cx.spawn(async move |page, cx| {
                        alive.await_notification().await;
                        let _ = page.update(cx, |page, cx| {
                            page.load_more(cx);
                        });
                    });
                }
            },
        }
    }

    fn apply_search_data(&mut self, search_result: &ModrinthSearchResult) {
        if self.pending_clear {
            self.pending_clear = false;
            self.hits.clear();
            self.total_hits = 1;
            self._delayed_clear_task = Task::ready(());
        }

        self.hits.extend(search_result.hits.iter().map(|hit| {
            let mut hit = hit.clone();
            if let Some(description) = hit.description {
                hit.description = Some(description.replace("\n", " ").into());
            }
            hit
        }));
        self.total_hits = search_result.total_hits;
    }

    fn render_items(&mut self, visible_range: Range<usize>, _window: &mut Window, cx: &mut Context<Self>) -> Vec<Div> {
        let theme = cx.theme();
        let bg_opacity = InterfaceConfig::get(cx).bg_opacity();
        let mut should_load_more = false;
        let items = visible_range
            .map(|index| {
                let Some(hit) = self.hits.get(index) else {
                    if let Some(search_error) = self.search_error.clone() {
                        return div().pl_3().pt_3().child(ErrorAlert::new(
                            t::instance::content::requesting_from_error("Modrinth").into(),
                            search_error,
                        ));
                    } else {
                        should_load_more = true;
                        return div().pl_3().pt_3().child(Skeleton::new().w_full().h(px(28.0 * 4.0)).rounded_lg());
                    }
                };

                let image = if let Some(icon_url) = &hit.icon_url
                    && !icon_url.is_empty()
                {
                    gpui::img(SharedUri::from(icon_url))
                        .with_fallback(|| Skeleton::new().rounded_lg().size_16().into_any_element())
                } else {
                    gpui::img(ImageSource::Resource(Resource::Embedded("images/default_mod.png".into())))
                };

                let name = hit
                    .title
                    .as_ref()
                    .map(Arc::clone)
                    .map(SharedString::new)
                    .unwrap_or(t::instance::content::unnamed().into());
                let author = t::instance::content::by(&hit.author);
                let description = hit
                    .description
                    .clone()
                    .map(SharedString::new)
                    .unwrap_or(t::instance::content::no_description().into());

                let author_line = div().text_color(theme.muted_foreground).text_sm().pb_px().child(author);

                let client_side = hit.client_side.unwrap_or(ModrinthSideRequirement::Unknown);
                let server_side = hit.server_side.unwrap_or(ModrinthSideRequirement::Unknown);

                let (env_icon, env_name) = env_display(client_side, server_side);

                let environment = h_flex().gap_1().child(env_icon).child(env_name);

                let categories = hit.display_categories.iter().flat_map(|categories| {
                    categories.iter().filter_map(|category| {
                        if category == "minecraft" {
                            return None;
                        }

                        let icon = icon_for(category).unwrap_or("icons/diamond.svg");
                        let icon = Icon::empty().path(icon);
                        let translated_category =
                            t::modrinth::category::get(category, false).unwrap_or("missing_translation");
                        Some(h_flex().gap_1().child(icon).child(translated_category))
                    })
                });

                let downloads = h_flex().gap_1().child(PandoraIcon::Download).child(format_downloads(hit.downloads));

                let open_project_page = {
                    let project_id = hit.project_id.clone();
                    let project_title = name.clone();
                    let data = self.data.clone();
                    let install_for = self.install_for;
                    move |window: &mut Window, cx: &mut App| {
                        let install_for_name = install_for.and_then(|id| {
                            crate::entity::instance::InstanceEntries::find_name_by_id(&data.instances, id, cx)
                        });
                        let config = InterfaceConfig::get(cx);
                        let mut new_path: Vec<ui::PageType> = config.page_path.to_vec();
                        new_path.push(config.main_page.clone());
                        crate::root::switch_page(
                            ui::PageType::ModrinthProject {
                                project_id: SharedString::new(project_id.clone()),
                                project_title: project_title.clone(),
                                install_for: install_for_name,
                            },
                            &new_path,
                            window,
                            cx,
                        );
                    }
                };

                let primary_action = self.get_primary_action(&hit.project_id, cx);

                let install_button = Button::new(("install", index))
                    .label(primary_action.text())
                    .icon(primary_action.icon())
                    .with_variant(primary_action.button_variant())
                    .on_click({
                        let data = self.data.clone();
                        let name = name.clone();
                        let project_id = hit.project_id.clone();
                        let install_for = self.install_for.clone();
                        let project_type = hit.project_type;

                        move |_, window, cx| {
                            cx.stop_propagation();

                            if project_type != ModrinthProjectType::Other {
                                primary_action.perform(
                                    name.clone(),
                                    &project_id,
                                    project_type,
                                    install_for,
                                    &data,
                                    window,
                                    cx,
                                );
                            } else {
                                window.push_notification(
                                    (NotificationType::Error, t::instance::content::install::unknown_type()),
                                    cx,
                                );
                            }
                        }
                    });

                let item = h_flex()
                    .rounded_lg()
                    .px_4()
                    .py_2()
                    .gap_4()
                    .h_32()
                    .border_color(theme.border)
                    .bg(theme.group_box.opacity(bg_opacity * 0.4))
                    .border_1()
                    .size_full()
                    .child(image.rounded_lg().size_16().min_w_16().min_h_16())
                    .child(
                        v_flex()
                            .id(("open-project", index))
                            .h(px(104.0))
                            .flex_grow(1.0)
                            .gap_1()
                            .overflow_hidden()
                            .cursor_pointer()
                            .hover(|style| style.underline())
                            .on_click({
                                let open_project_page = open_project_page.clone();
                                move |_, window, cx| {
                                    open_project_page(window, cx);
                                }
                            })
                            .child(h_flex().gap_1().items_end().line_clamp(1).text_lg().child(name).child(author_line))
                            .child(
                                div()
                                    .text_decoration_0()
                                    .flex_auto()
                                    .line_height(px(20.0))
                                    .line_clamp(2)
                                    .child(description),
                            )
                            .child(
                                h_flex()
                                    .text_decoration_0()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .gap_2p5()
                                    .children(std::iter::once(environment).chain(categories)),
                            ),
                    )
                    .child(v_flex().items_end().child(downloads).child(install_button));

                div().pl_3().pt_3().child(item)
            })
            .collect();

        if should_load_more {
            self.load_more(cx);
        }

        items
    }

    pub fn get_primary_action(&self, project_id: &str, cx: &App) -> PrimaryAction {
        let installed_content = self.all_installed_content_by_project.get(project_id);
        get_primary_action(self.can_install_latest, installed_content, cx)
    }
}

#[derive(PartialEq, Eq)]
pub enum PrimaryAction {
    Install,
    Reinstall,
    InstallLatest,
    CheckForUpdates,
    ErrorCheckingForUpdates,
    UpToDate,
    Update(Vec<InstanceContentID>),
}

impl PrimaryAction {
    pub fn text(&self) -> SharedString {
        match self {
            PrimaryAction::Install => t::instance::content::install::label(),
            PrimaryAction::Reinstall => t::instance::content::install::reinstall(),
            PrimaryAction::InstallLatest => t::instance::content::install::latest(),
            PrimaryAction::CheckForUpdates => t::instance::content::update::check::label(true),
            PrimaryAction::ErrorCheckingForUpdates => t::common::error(),
            PrimaryAction::UpToDate => t::instance::content::update::check::up_to_date(),
            PrimaryAction::Update(..) => t::instance::content::update::label(),
        }
        .into()
    }

    pub fn icon(&self) -> PandoraIcon {
        match self {
            PrimaryAction::Install => PandoraIcon::Download,
            PrimaryAction::Reinstall => PandoraIcon::Download,
            PrimaryAction::InstallLatest => PandoraIcon::Download,
            PrimaryAction::CheckForUpdates => PandoraIcon::RefreshCcw,
            PrimaryAction::ErrorCheckingForUpdates => PandoraIcon::TriangleAlert,
            PrimaryAction::UpToDate => PandoraIcon::Check,
            PrimaryAction::Update(..) => PandoraIcon::Download,
        }
    }

    pub fn button_variant(&self) -> ButtonVariant {
        match self {
            PrimaryAction::Install => ButtonVariant::Success,
            PrimaryAction::Reinstall => ButtonVariant::Success,
            PrimaryAction::InstallLatest => ButtonVariant::Success,
            PrimaryAction::CheckForUpdates => ButtonVariant::Warning,
            PrimaryAction::ErrorCheckingForUpdates => ButtonVariant::Danger,
            PrimaryAction::UpToDate => ButtonVariant::Secondary,
            PrimaryAction::Update(..) => ButtonVariant::Success,
        }
    }

    pub fn perform(
        &self,
        name: SharedString,
        project_id: &Arc<str>,
        project_type: ModrinthProjectType,
        install_for: Option<InstanceID>,
        data: &DataEntities,
        window: &mut Window,
        cx: &mut App,
    ) {
        match self {
            PrimaryAction::Install | PrimaryAction::Reinstall => {
                crate::modals::modrinth_install::open(
                    name,
                    project_id.clone(),
                    project_type,
                    install_for,
                    data,
                    window,
                    cx,
                );
            },
            PrimaryAction::InstallLatest => {
                let Some(install_for) = install_for else {
                    window.push_notification((NotificationType::Error, t::instance::unable_to_find()), cx);
                    return;
                };

                let Some(entry) = data.instances.read(cx).entries.get(&install_for) else {
                    window.push_notification((NotificationType::Error, t::instance::unable_to_find()), cx);
                    return;
                };

                let instance = entry.read(cx);
                let loader = instance.configuration.loader;
                let minecraft_version = instance.configuration.minecraft_version;

                let content_install = ContentInstall {
                    target: InstallTarget::Instance(instance.id),
                    loader,
                    minecraft_version,
                    files: [ContentInstallFile {
                        replace_old: None,
                        path: bridge::install::ContentInstallPath::automatic(),
                        download: ContentDownload::Modrinth {
                            project_id: project_id.clone(),
                            version_id: None,
                            install_dependencies: true,
                        },
                        content_source: ContentSource::ModrinthProject {
                            project_id: project_id.clone(),
                        },
                        reason: ContentInstallReason::Standalone,
                    }]
                    .into(),
                };

                crate::root::start_install(content_install, &data.backend_handle, window, cx);
            },
            PrimaryAction::CheckForUpdates => {
                let modal_action = ModalAction::default();
                data.backend_handle.send(MessageToBackend::UpdateCheck {
                    instance: install_for.unwrap(),
                    modal_action: modal_action.clone(),
                });
                crate::modals::generic::show_notification(
                    window,
                    cx,
                    t::instance::content::update::check::error().into(),
                    modal_action,
                );
            },
            PrimaryAction::ErrorCheckingForUpdates => {},
            PrimaryAction::UpToDate => {},
            PrimaryAction::Update(ids) => {
                let modal_action = ModalAction::default();
                data.backend_handle.send(MessageToBackend::UpdateContent {
                    instance: install_for.unwrap(),
                    content_ids: ids.clone(),
                    modal_action: modal_action.clone(),
                });
                crate::modals::generic::show_notification(
                    window,
                    cx,
                    t::instance::content::update::error().into(),
                    modal_action,
                );
            },
        }
    }
}

impl Page for ModrinthSearchPage {
    fn controls(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }

    fn scrollable(&self, _cx: &App) -> bool {
        false
    }
}

impl Render for ModrinthSearchPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can_load_more = self.total_hits > self.hits.len();
        let scroll_handle = self.scroll_handle.clone();

        let item_count = self.hits.len()
            + if can_load_more || self.search_error.is_some() {
                1
            } else {
                0
            };

        if let Some(content_states) = &self.content_states {
            content_states.observe_all();
        }

        let list = h_flex()
            .image_cache(self.image_cache.clone())
            .size_full()
            .overflow_y_hidden()
            .child(
                uniform_list("uniform-list", item_count, cx.processor(Self::render_items))
                    .size_full()
                    .track_scroll(&scroll_handle),
            )
            .child(div().w_3().h_full().py_3().child(Scrollbar::vertical(&scroll_handle)));

        let mut top_bar = h_flex().w_full().gap_3().child(Input::new(&self.search_state));

        if self.can_install_latest {
            let install_latest = InterfaceConfig::get(cx).content_install_latest;
            top_bar = top_bar.child(
                Checkbox::new("install-latest")
                    .label(t::instance::content::install::latest())
                    .tooltip(t::instance::content::install::always_latest())
                    .checked(install_latest)
                    .on_click({
                        move |value, _, cx| {
                            InterfaceConfig::get_mut(cx).content_install_latest = *value;
                        }
                    }),
            );
        }

        let theme = cx.theme();
        let bg_opacity = InterfaceConfig::get(cx).bg_opacity();
        let content = v_flex().size_full().gap_3().p_3().pl_0().child(top_bar).child(
            div()
                .size_full()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .bg(theme.group_box.opacity(bg_opacity * 0.4))
                .child(list),
        );

        let disabled_color = cx.theme().button_foreground.opacity(0.5);
        let selection_button = |id: &'static str, selected: bool| -> Button {
            Button::new(id).selected(selected).when(!selected, |b| b.text_color(disabled_color))
        };

        let config = InterfaceConfig::get(cx);
        let filter_project_type = config.modrinth_page_project_type;

        let type_button_group = ButtonGroup::new("type")
            .layout(Axis::Vertical)
            .outline()
            .child(
                selection_button("mods", filter_project_type == ModrinthProjectType::Mod)
                    .label(t::instance::content::mods()),
            )
            .child(
                selection_button("modpacks", filter_project_type == ModrinthProjectType::Modpack)
                    .label(t::instance::content::modpacks()),
            )
            .child(
                selection_button("resourcepacks", filter_project_type == ModrinthProjectType::Resourcepack)
                    .label(t::instance::content::resourcepacks()),
            )
            .child(
                selection_button("shaders", filter_project_type == ModrinthProjectType::Shader)
                    .label(t::instance::content::shaders()),
            )
            .on_click(cx.listener(|page, clicked: &Vec<usize>, window, cx| match clicked[0] {
                0 => page.set_project_type(ModrinthProjectType::Mod, window, cx),
                1 => page.set_project_type(ModrinthProjectType::Modpack, window, cx),
                2 => page.set_project_type(ModrinthProjectType::Resourcepack, window, cx),
                3 => page.set_project_type(ModrinthProjectType::Shader, window, cx),
                _ => {},
            }));

        let loader_button_group =
            if filter_project_type == ModrinthProjectType::Mod || filter_project_type == ModrinthProjectType::Modpack {
                Some(
                    ButtonGroup::new("loader_group")
                        .layout(Axis::Vertical)
                        .outline()
                        .multiple(true)
                        .child(
                            selection_button("fabric", self.filter_loaders.contains(Loader::Fabric))
                                .label(t::modrinth::category::fabric()),
                        )
                        .child(
                            selection_button("forge", self.filter_loaders.contains(Loader::Forge))
                                .label(t::modrinth::category::forge()),
                        )
                        .child(
                            selection_button("neoforge", self.filter_loaders.contains(Loader::NeoForge))
                                .label(t::modrinth::category::neoforge()),
                        )
                        .on_click(cx.listener(|page, clicked: &Vec<usize>, window, cx| {
                            page.set_filter_loaders(
                                clicked
                                    .iter()
                                    .filter_map(|index| match index {
                                        0 => Some(Loader::Fabric),
                                        1 => Some(Loader::Forge),
                                        2 => Some(Loader::NeoForge),
                                        _ => None,
                                    })
                                    .collect(),
                                window,
                                cx,
                            );
                        })),
                )
            } else {
                None
            };

        let categories = match filter_project_type {
            ModrinthProjectType::Mod => FILTER_MOD_CATEGORIES,
            ModrinthProjectType::Modpack => FILTER_MODPACK_CATEGORIES,
            ModrinthProjectType::Resourcepack => FILTER_RESOURCEPACK_CATEGORIES,
            ModrinthProjectType::Shader => FILTER_SHADERPACK_CATEGORIES,
            ModrinthProjectType::Other => &[],
        };

        let is_category_shown = self.show_categories.load(std::sync::atomic::Ordering::Relaxed);
        let show_categories = self.show_categories.clone();

        let category = v_flex()
            .gap_1()
            .child(
                Button::new("toggle-categories")
                    .label(t::instance::content::categories())
                    .icon(if is_category_shown {
                        PandoraIcon::ChevronDown
                    } else {
                        PandoraIcon::ChevronRight
                    })
                    .when(!is_category_shown, |this| this.outline())
                    .on_click(move |_, _, _| {
                        show_categories.store(!is_category_shown, std::sync::atomic::Ordering::Relaxed);
                    }),
            )
            .when(is_category_shown, |this| {
                this.child(
                    ButtonGroup::new("category_group")
                        .layout(Axis::Vertical)
                        .outline()
                        .multiple(true)
                        .children(categories.iter().map(|id| {
                            selection_button(*id, self.filter_categories.contains(id)).child(
                                h_flex()
                                    .w_full()
                                    .justify_start()
                                    .gap_2()
                                    .when_some(icon_for(id), |this, icon| this.child(Icon::empty().path(icon)))
                                    .child(t::modrinth::category::get(id, true).unwrap_or("missing_translation")),
                            )
                        }))
                        .on_click(cx.listener(|page, clicked: &Vec<usize>, window, cx| {
                            page.set_filter_categories(
                                clicked.iter().filter_map(|index| categories.get(*index).map(|s| *s)).collect(),
                                window,
                                cx,
                            );
                        })),
                )
            })
            .into_any_element();

        let is_sort_shown = self.show_sort_options.load(std::sync::atomic::Ordering::Relaxed);
        let show_sort_options = self.show_sort_options.clone();

        let sort = v_flex()
            .gap_1()
            .child(
                Button::new("toggle-sort")
                    .label(t::instance::content::sort())
                    .icon(if is_sort_shown {
                        PandoraIcon::ChevronDown
                    } else {
                        PandoraIcon::ChevronRight
                    })
                    .when(!is_sort_shown, |this| this.outline())
                    .on_click(move |_, _, _| {
                        show_sort_options.store(!is_sort_shown, std::sync::atomic::Ordering::Relaxed);
                    }),
            )
            .when(is_sort_shown, |this| {
                this.child(
                    ButtonGroup::new("sort_group")
                        .layout(Axis::Vertical)
                        .outline()
                        .children(ModrinthSearchIndex::iter().map(|search_index| {
                            selection_button(search_index.as_str(), search_index == self.sort_option).child(
                                h_flex().w_full().justify_start().gap_2().child(
                                    t::modrinth::sort::get(search_index.as_str()).unwrap_or("missing_translation"),
                                ),
                            )
                        }))
                        .on_click(cx.listener(move |page, clicked: &Vec<usize>, window, cx| {
                            let sort_option = ModrinthSearchIndex::iter().nth(clicked[0]).unwrap_or_default();
                            page.set_sort_option(sort_option, window, cx);
                        })),
                )
            })
            .into_any_element();

        let is_mod =
            filter_project_type == ModrinthProjectType::Mod || filter_project_type == ModrinthProjectType::Modpack;
        let filter_version_toggle = if is_mod && let Some(filter_version) = self.filter_version {
            let title = format!("{}: {}", t::instance::version(), filter_version);
            Some(
                selection_button("filter_version", InterfaceConfig::get(cx).content_filter_version)
                    .label(title)
                    .outline()
                    .on_click(cx.listener(|page, _, _, cx| {
                        let cfg = InterfaceConfig::get_mut(cx);
                        cfg.content_filter_version = !cfg.content_filter_version;
                        page.reload(cx);
                    })),
            )
        } else {
            None
        };

        let parameters = v_flex()
            .h_full()
            .overflow_y_scrollbar()
            .w_auto()
            .min_w(px(200.0))
            .p_3()
            .gap_3()
            .child(type_button_group)
            .when_some(loader_button_group, |this, group| this.child(group))
            .when_some(filter_version_toggle, |this, button| this.child(button))
            .child(category)
            .child(sort);

        h_flex().flex_1().min_h_0().size_full().child(parameters).child(content)
    }
}

pub fn icon_for(str: &str) -> Option<&'static str> {
    match str {
        "forge" => Some("icons/anvil.svg"),
        "fabric" => Some("icons/scroll.svg"),
        "neoforge" => Some("icons/cat.svg"),
        "quilt" => Some("icons/grid-2x2.svg"),
        "adventure" => Some("icons/compass.svg"),
        "cursed" => Some("icons/bug.svg"),
        "decoration" => Some("icons/house.svg"),
        "economy" => Some("icons/dollar-sign.svg"),
        "equipment" | "combat" => Some("icons/swords.svg"),
        "food" => Some("icons/carrot.svg"),
        "game-mechanics" => Some("icons/sliders-vertical.svg"),
        "library" | "items" => Some("icons/book.svg"),
        "magic" => Some("icons/wand.svg"),
        "management" => Some("icons/server.svg"),
        "minigame" => Some("icons/award.svg"),
        "mobs" | "entities" => Some("icons/cat.svg"),
        "optimization" => Some("icons/zap.svg"),
        "social" => Some("icons/message-circle.svg"),
        "storage" => Some("icons/archive.svg"),
        "technology" => Some("icons/hard-drive.svg"),
        "transportation" => Some("icons/truck.svg"),
        "utility" => Some("icons/briefcase.svg"),
        "worldgen" | "locale" => Some("icons/globe.svg"),
        "audio" => Some("icons/headphones.svg"),
        "blocks" | "rift" => Some("icons/box.svg"),
        "core-shaders" => Some("icons/cpu.svg"),
        "fonts" => Some("icons/type.svg"),
        "gui" => Some("icons/panels-top-left.svg"),
        "models" => Some("icons/layers.svg"),
        "cartoon" => Some("icons/brush.svg"),
        "fantasy" => Some("icons/wand-sparkles.svg"),
        "realistic" => Some("icons/camera.svg"),
        "semi-realistic" => Some("icons/film.svg"),
        "vanilla-like" => Some("icons/ice-cream-cone.svg"),
        "atmosphere" => Some("icons/cloud-sun-rain.svg"),
        "colored-lighting" => Some("icons/palette.svg"),
        "foliage" => Some("icons/tree-pine.svg"),
        "path-tracing" => Some("icons/waypoints.svg"),
        "pbr" => Some("icons/lightbulb.svg"),
        "reflections" => Some("icons/flip-horizontal-2.svg"),
        "shadows" => Some("icons/mountain.svg"),
        "challenging" => Some("icons/chart-no-axes-combined.svg"),
        "kitchen-sink" => Some("icons/bath.svg"),
        "lightweight" | "liteloader" => Some("icons/feather.svg"),
        "multiplayer" => Some("icons/users.svg"),
        "quests" => Some("icons/network.svg"),
        "modded" => Some("icons/puzzle.svg"),
        "simplistic" => Some("icons/box.svg"),
        "themed" => Some("icons/palette.svg"),
        "tweaks" => Some("icons/sliders-vertical.svg"),
        _ => None,
    }
}

const FILTER_MOD_CATEGORIES: &[&'static str] = &[
    "adventure",
    "cursed",
    "decoration",
    "economy",
    "equipment",
    "food",
    "library",
    "magic",
    "management",
    "minigame",
    "mobs",
    "optimization",
    "social",
    "storage",
    "technology",
    "transportation",
    "utility",
    "worldgen",
];

const FILTER_MODPACK_CATEGORIES: &[&'static str] = &[
    "adventure",
    "challenging",
    "combat",
    "kitchen-sink",
    "lightweight",
    "magic",
    "multiplayer",
    "optimization",
    "quests",
    "technology",
];

const FILTER_RESOURCEPACK_CATEGORIES: &[&'static str] = &[
    "combat",
    "cursed",
    "decoration",
    "modded",
    "realistic",
    "simplistic",
    "themed",
    "tweaks",
    "utility",
    "vanilla-like",
];

const FILTER_SHADERPACK_CATEGORIES: &[&'static str] = &[
    "cartoon",
    "cursed",
    "fantasy",
    "realistic",
    "semi-realistic",
    "vanilla-like",
];
