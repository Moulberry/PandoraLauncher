use std::{cell::RefCell, ffi::OsStr, path::{Path, PathBuf}, rc::Rc, sync::Arc};

use bridge::message::MessageToBackend;
use gpui::*;
use gpui_component::{Disableable, button::{Button, ButtonVariants}, h_flex};

use crate::{FrontendDirectories, component::path_label::PathLabel, interface_config::InterfaceConfig, settings::{SettingGroup, SettingItem, SettingItemWidget, SettingPage, SettingsRoot}};

pub(super) fn create_page(window: &mut Window, cx: &mut App) -> SettingPage {
    SettingPage {
        title: t::settings::files,
        groups: vec![
            SettingGroup {
                title: None,
                items: vec![
                    SettingItem {
                        title: t::settings::files::root_folder,
                        description: t::settings::files::root_folder_desc,
                        widget: create_folder_widget("root-folder", root_folder, MessageToBackend::SetLauncherRootFolder, false, window, cx),
                        ..Default::default()
                    },
                    SettingItem {
                        title: t::settings::files::synced_folder,
                        description: t::settings::files::synced_folder_desc,
                        widget: create_folder_widget("synced-folder", synced_folder, MessageToBackend::SetSyncedFolder, true, window, cx),
                        ..Default::default()
                    },
                    SettingItem {
                        title: t::settings::files::instance_backup_folder,
                        description: t::settings::files::instance_backup_folder_desc,
                        widget: create_backup_folder_widget(cx),
                        ..Default::default()
                    },
                    SettingItem {
                        title: t::settings::files::instance_backup,
                        description: t::settings::files::instance_backup_desc,
                        widget: SettingItemWidget::Any(Rc::new(|_, cx| {
                            let folder = InterfaceConfig::get(cx).instance_backup_folder.clone();
                            h_flex().gap_2()
                                .child(backup_button("backup-instances", t::settings::files::backup_now(), MessageToBackend::BackupInstances, folder.clone(), cx).success())
                                .child(backup_button("restore-instances", t::settings::files::restore_missing(), MessageToBackend::RestoreInstances, folder, cx).info())
                                .into_any_element()
                        })),
                        ..Default::default()
                    },
                ].into(),
                searched_items: None
            },
        ].into(),
        searched_groups: None
    }
}

fn root_folder(cx: &App) -> Arc<Path> {
    FrontendDirectories::global(cx).canonical_root_folder.clone()
}

fn synced_folder(cx: &App) -> Arc<Path> {
    let path = root_folder(cx).join("synced");
    dunce::canonicalize(&path).map(Arc::from).unwrap_or_else(|_| path.into())
}

fn create_folder_widget(
    id: &'static str,
    get_path: fn(&App) -> Arc<Path>,
    message: fn(PathBuf) -> MessageToBackend,
    pick_existing: bool,
    _window: &mut Window,
    cx: &mut App,
) -> SettingItemWidget {
    let path_label = RefCell::new(PathLabel::new(get_path(cx), true));

    SettingItemWidget::Any(Rc::new(move |_, cx| {
        let mut path_label = path_label.borrow_mut();

        let current_path = get_path(cx);
        if current_path != path_label.path() {
            *path_label = PathLabel::new(current_path.clone(), true);
        }

        path_label.button(id).on_click(cx.listener(move |root, _, window, cx| {
            let new_path_receiver = (!pick_existing).then(|| cx.prompt_for_new_path(
                current_path.parent().unwrap_or(Path::new(".")),
                current_path.file_name().and_then(OsStr::to_str)
            ));
            let existing_path_receiver = pick_existing.then(|| cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: None,
            }));

            let handle = root.backend_handle.clone();
            window.spawn(cx, async move |_| {
                let path = match (new_path_receiver, existing_path_receiver) {
                    (Some(receiver), _) => receiver.await.ok().and_then(Result::ok).flatten(),
                    (_, Some(receiver)) => receiver.await.ok().and_then(Result::ok).flatten().and_then(|paths| paths.into_iter().next()),
                    _ => None,
                };
                let Some(path) = path else {
                    return;
                };
                handle.send(message(path));
            }).detach();
        })).into_any_element()
    }))
}

fn create_backup_folder_widget(cx: &mut App) -> SettingItemWidget {
    let path_label = RefCell::new(InterfaceConfig::get(cx).instance_backup_folder.clone().map(|path| PathLabel::new(path, true)));

    SettingItemWidget::Any(Rc::new(move |_, cx| {
        let mut path_label = path_label.borrow_mut();

        let current_path = InterfaceConfig::get(cx).instance_backup_folder.clone();
        if current_path != path_label.as_ref().map(PathLabel::path) {
            *path_label = current_path.map(|path| PathLabel::new(path, true));
        }

        PathLabel::button_opt(&path_label, "instance-backup-folder").on_click(cx.listener(|root, _, window, cx| {
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: None,
            });
            let handle = root.backend_handle.clone();
            window.spawn(cx, async move |cx| {
                let Ok(Ok(Some(paths))) = receiver.await else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                handle.send(MessageToBackend::SetInstanceBackupFolder(path.clone()));
                _ = cx.update(|window, cx| {
                    InterfaceConfig::get_mut(cx).instance_backup_folder = Some(path.into());
                    window.refresh();
                });
            }).detach();
        })).into_any_element()
    }))
}

fn backup_button(
    id: &'static str,
    label: &'static str,
    message: fn(PathBuf) -> MessageToBackend,
    folder: Option<Arc<Path>>,
    cx: &mut Context<SettingsRoot>,
) -> Button {
    Button::new(id).label(label).disabled(folder.is_none()).on_click(cx.listener(move |root, _, _, _| {
        if let Some(folder) = &folder {
            root.backend_handle.send(message(folder.to_path_buf()));
        }
    }))
}
