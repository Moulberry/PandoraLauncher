use bridge::{
    instance::{InstanceContentID, InstanceID},
    message::MessageToBackend,
};
use gpui::{prelude::*, *};
use gpui_component::{
    WindowExt,
    button::{Button, ButtonVariants},
    dialog::Dialog,
    h_flex, v_flex,
};
use schema::content::ContentSourceOrigin;

use crate::entity::DataEntities;

struct AssociateSourceDialog {
    title: SharedString,
    instance_id: InstanceID,
    ids: Vec<InstanceContentID>,
    data: DataEntities,
}

pub fn open(
    instance_id: InstanceID,
    ids: Vec<InstanceContentID>,
    data: &DataEntities,
    window: &mut Window,
    cx: &mut App,
) {
    let title = if ids.len() == 1 {
        SharedString::new_static(t::instance::content::associate_source::title_single())
    } else {
        t::instance::content::associate_source::title_n(ids.len()).into()
    };

    let dialog = AssociateSourceDialog {
        title,
        instance_id,
        ids,
        data: data.clone(),
    };

    dialog.show(window, cx);
}

impl AssociateSourceDialog {
    fn show(self, window: &mut Window, cx: &mut App) {
        let dialog = cx.new(|_| self);
        window.open_dialog(cx, move |modal, window, cx| dialog.update(cx, |this, cx| this.render(modal, window, cx)));
    }

    fn render(&mut self, modal: Dialog, _window: &mut Window, cx: &mut Context<Self>) -> Dialog {
        let buttons = h_flex()
            .gap_2()
            .child(Button::new("mr").label("Modrinth").success().on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    this.data.backend_handle.send(MessageToBackend::AssociateSource {
                        instance_id: this.instance_id,
                        ids: this.ids.clone(),
                        origin: ContentSourceOrigin::Modrinth,
                    });
                    window.close_all_dialogs(cx);
                },
            )))
            .child(Button::new("cf").label("CurseForge").success().on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    this.data.backend_handle.send(MessageToBackend::AssociateSource {
                        instance_id: this.instance_id,
                        ids: this.ids.clone(),
                        origin: ContentSourceOrigin::Curseforge,
                    });
                    window.close_all_dialogs(cx);
                },
            )))
            .child(Button::new("cancel").label("Cancel").on_click(|_: &ClickEvent, window, cx| {
                window.close_all_dialogs(cx);
            }));

        let warning = div().text_sm().child(t::instance::content::associate_source::warning());

        let content = v_flex().gap_2().child(buttons).child(warning);

        modal.title(self.title.clone()).child(content)
    }
}
