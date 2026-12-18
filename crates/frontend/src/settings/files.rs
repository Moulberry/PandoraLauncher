use std::{cell::RefCell, ffi::OsStr, rc::Rc};

use bridge::message::MessageToBackend;
use gpui::*;

use crate::{FrontendDirectories, component::path_label::PathLabel, settings::{SettingGroup, SettingItem, SettingItemWidget, SettingPage}};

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
                        widget: create_root_folder_widget(window, cx),
                        ..Default::default()
                    },
                ].into(),
                searched_items: None
            },
        ].into(),
        searched_groups: None
    }
}

fn create_root_folder_widget(_window: &mut Window, cx: &mut App) -> SettingItemWidget {
    let root_path = FrontendDirectories::global(cx).canonical_root_folder.clone();
    let path_label = RefCell::new(PathLabel::new(root_path.clone(), true));

    SettingItemWidget::Any(Rc::new(move |_, cx| {
        let mut path_label = path_label.borrow_mut();

        let root_path = FrontendDirectories::global(cx).canonical_root_folder.clone();
        if root_path != path_label.path() {
            *path_label = PathLabel::new(root_path.clone(), true);
        }

        let root_path = root_path.clone();
        path_label.button("root-folder").on_click(cx.listener(move |root, _, window, cx| {
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("Select Root Folder".into())
            });
            /*
            root_path.parent().unwrap_or(std::path::Path::new(".")),
            Some(root_path.file_name().and_then(OsStr::to_str).unwrap_or("PandoraLauncher")) */

            let handle = root.backend_handle.clone();
            window.spawn(cx, async move |_| {
                let Ok(Ok(Some(path))) = receiver.await else {
                    return;
                };
                let Some(path) = path.first() else {
                    return;
                };
                handle.send(MessageToBackend::SetLauncherRootFolder(path.clone()));
            }).detach();
        })).into_any_element()
    }))
}
