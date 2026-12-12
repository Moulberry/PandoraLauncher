use std::rc::Rc;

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
    let root_path = FrontendDirectories::global(cx).root_folder.clone();
    let path_label = PathLabel::new(root_path, true);

    SettingItemWidget::Any(Rc::new(move |_, _| {
        path_label.button("root-folder").on_click(|_, window, cx| {
            let receiver = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some("Select New Root Folder".into())
            });

            window.spawn(cx, async move |_| {
                let Ok(Ok(Some(result))) = receiver.await else {
                    return;
                };
                let Some(path) = result.first() else {
                    return;
                };
                dbg!(path);
            }).detach();
        }).into_any_element()
    }))
}
