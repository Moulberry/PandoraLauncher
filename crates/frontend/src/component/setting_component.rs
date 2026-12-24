use std::{cell::RefCell, rc::Rc};

use gpui::{
    AnyElement, AvailableSpace, ContentMask, Element, IntoElement, Pixels, SharedString, Size, TextStyle, WrappedLine,
    size,
};
use gpui_component::ActiveTheme;

pub struct SettingComponent {
    title: SharedString,
    description: SharedString,
    widget: AnyElement,
}

impl SettingComponent {
    pub fn new(title: SharedString, description: SharedString, widget: AnyElement) -> Self {
        Self {
            title,
            description,
            widget,
        }
    }
}

impl IntoElement for SettingComponent {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

struct ShapedState {
    label_width: Pixels,
    title: Vec<WrappedLine>,
    description: Vec<WrappedLine>,
    line_count: usize,
    needed_width: Pixels,
}

pub struct LayoutState {
    title: SharedString,
    description: SharedString,
    gap_size: Pixels,
    text_style: TextStyle,
    font_size: Pixels,
    line_height: Pixels,
    widget_size: Size<Pixels>,
    shaped: Option<ShapedState>,
}

impl LayoutState {
    fn get_shaped_state(&mut self, window: &mut gpui::Window, cx: &gpui::App, label_width: Pixels) -> &mut ShapedState {
        if let Some(previous) = &mut self.shaped {
            if previous.label_width != label_width {
                if cfg!(debug_assertions) {
                    panic!("label width changed: {} => {}", previous.label_width, label_width);
                } else {
                    self.shaped = None;
                }
            }
        }
        self.shaped.get_or_insert_with(|| {
            let title_shaped = window
                .text_system()
                .shape_text(
                    self.title.clone(),
                    self.font_size,
                    &[self.text_style.to_run(self.title.len())],
                    Some(label_width),
                    None,
                )
                .unwrap();

            let mut background_style = self.text_style.clone();
            background_style.color = cx.theme().muted_foreground;
            let description_shaped = window
                .text_system()
                .shape_text(
                    self.description.clone(),
                    self.font_size,
                    &[background_style.to_run(self.description.len())],
                    Some(label_width),
                    None,
                )
                .unwrap();

            let line_count = title_shaped.iter().map(|line| line.wrap_boundaries().len() + 1).sum::<usize>()
                + description_shaped.iter().map(|line| line.wrap_boundaries().len() + 1).sum::<usize>();

            let mut needed_width = label_width + self.gap_size + self.widget_size.width;
            if line_count == title_shaped.len() + description_shaped.len() {
                let max_width = title_shaped
                    .iter()
                    .map(|line| line.width())
                    .max()
                    .max(description_shaped.iter().map(|line| line.width()).max());
                needed_width = max_width.unwrap_or(Pixels::ZERO) + self.gap_size + self.widget_size.width;
            }

            ShapedState {
                label_width,
                title: title_shaped.into_vec(),
                description: description_shaped.into_vec(),
                line_count,
                needed_width,
            }
        })
    }
}

impl Element for SettingComponent {
    type RequestLayoutState = Rc<RefCell<LayoutState>>;
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let state = {
            let available_space_for_widget = Size::new(AvailableSpace::MaxContent, AvailableSpace::MinContent);
            let widget_size = self.widget.layout_as_root(available_space_for_widget, window, cx);

            let rem_size = window.rem_size();
            let gap_size = rem_size * 0.5;
            let text_style = window.text_style();
            let font_size = text_style.font_size.to_pixels(rem_size) * 0.875;
            let line_height = text_style.line_height.to_pixels(font_size.into(), rem_size);

            Rc::new(RefCell::new(LayoutState {
                title: self.title.clone(),
                description: self.description.clone(),
                gap_size,
                text_style,
                font_size,
                line_height,
                widget_size,
                shaped: None,
            }))
        };

        let mut style = gpui::Style::default();
        style.size.width = gpui::DefiniteLength::Fraction(1.0).into();
        style.min_size.width = gpui::DefiniteLength::Fraction(1.0).into();
        style.max_size.width = gpui::DefiniteLength::Fraction(1.0).into();

        let state_for_layout = state.clone();
        let layout_id = window.request_measured_layout(style, move |known, available_space, window, cx| {
            let mut layout_state = state_for_layout.borrow_mut();

            let width = known.width.unwrap_or(match available_space.width {
                AvailableSpace::Definite(pixels) => pixels,
                AvailableSpace::MinContent | AvailableSpace::MaxContent => return Size::default(),
            });
            let label_width = (width * 0.6).ceil();

            let shaped = layout_state.get_shaped_state(window, cx, label_width);
            let line_count = shaped.line_count;
            let needed_width = shaped.needed_width;

            let label_height = layout_state.line_height * line_count;

            let height = if width >= needed_width {
                label_height.max(layout_state.widget_size.height)
            } else {
                label_height + layout_state.gap_size + layout_state.widget_size.height
            };

            size(width, height)
        });

        (layout_id, state)
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        layout_state: &mut Self::RequestLayoutState,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        let mut layout_state = layout_state.borrow_mut();

        let width = bounds.size.width;
        let label_width = (width * 0.6).ceil();

        if width < layout_state.widget_size.width {
            let available_space_for_widget = Size::new(AvailableSpace::Definite(width), AvailableSpace::MinContent);
            self.widget.layout_as_root(available_space_for_widget, window, cx);
        }

        let shaped = layout_state.get_shaped_state(window, cx, label_width);
        let line_count = shaped.line_count;
        let needed_width = shaped.needed_width;

        if bounds.size.width >= needed_width {
            let mut right_origin = bounds.origin;
            right_origin.x += bounds.size.width - layout_state.widget_size.width;
            right_origin.y += (bounds.size.height - layout_state.widget_size.height) / 2.0;
            self.widget.prepaint_at(right_origin, window, cx);
        } else {
            let mut right_origin = bounds.origin;
            right_origin.y += layout_state.line_height * line_count + layout_state.gap_size;
            self.widget.prepaint_at(right_origin, window, cx);
        }
    }

    fn paint(
        &mut self,
        _global_id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        layout_state: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) {
        let mut layout_state = layout_state.borrow_mut();

        let line_height = layout_state.line_height;
        let shaped = layout_state.get_shaped_state(window, cx, (bounds.size.width * 0.6).ceil());

        let mut text_origin = bounds.origin.clone();
        for line in &shaped.title {
            _ = line.paint(text_origin, line_height, gpui::TextAlign::Left, Some(bounds), window, cx);
            text_origin.y += line_height * (line.wrap_boundaries().len() + 1);
        }
        for line in &shaped.description {
            _ = line.paint(text_origin, line_height, gpui::TextAlign::Left, Some(bounds), window, cx);
            text_origin.y += line_height * (line.wrap_boundaries().len() + 1);
        }

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.widget.paint(window, cx);
        });
    }
}
