//! Native todo management window. Vivo changes stay in a separate local overlay.

use crate::app::{App, Env};
use crate::model::{TodoItem, TodoList, WEEKDAY_NAMES};
use crate::paint::{self, capsule, Card, H};
use crate::theme::{self, size, W};
use crate::vivo_todo::{Feed, Item};
use eframe::egui::{self, Button, Label, RichText, ScrollArea, TextEdit, Ui};
use std::time::Duration;

const ROW_HEIGHT: f32 = 50.0;
const PREVIEW_ROWS_PER_COLUMN: usize = 4;
const PREVIEW_TASK_LIMIT: usize = PREVIEW_ROWS_PER_COLUMN * 2;
const PREVIEW_ROW_PITCH: f32 = 25.0;

fn preview_extra_height(count: usize) -> f32 {
    let rows = count.min(PREVIEW_TASK_LIMIT).div_ceil(2);
    rows.saturating_sub(2) as f32 * PREVIEW_ROW_PITCH
}

fn preview_task_area(count: usize) -> egui::Rect {
    egui::Rect::from_min_max(egui::pos2(41.0, 31.0), egui::pos2(377.0, 92.0 + preview_extra_height(count)))
}


#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Local(String),
    Vivo(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    All,
    #[default]
    Pending,
    Completed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Sort {
    #[default]
    Source,
    Due,
    Newest,
}

struct Row<'a> {
    key: Key,
    title: &'a str,
    done: bool,
    computer_only: bool,
    changeable: bool,
    scheduled: bool,
    reminder: Option<String>,
    due: Option<&'a str>,
    created: Option<i64>,
}

fn rows<'a>(local: &'a TodoList, vivo: &'a Feed, today: &'a str) -> impl Iterator<Item = Row<'a>> {
    local.items.iter().map(move |item| Row {
        key: Key::Local(item.id.clone()),
        title: &item.text,
        done: item.done_for(today),
        computer_only: false,
        changeable: item.scheduled_on(today) || item.done_for(today),
        scheduled: item.scheduled_on(today),
        reminder: item.reminder_text(),
        due: item.due.as_deref(),
        created: item.created_at,
    }).chain(vivo.items().iter().map(move |item| {
        let computer_only = item.done != Some(true) && vivo.local_done(&item.id);
        Row {
            key: Key::Vivo(item.id.clone()),
            title: &item.text,
            done: item.done == Some(true) || computer_only,
            computer_only,
            changeable: item.done == Some(false) && !vivo.overlay_error(),
            scheduled: true,
            reminder: None,
            due: None,
            created: None,
        }
    }))
}

fn visible_rows<'a>(rows: impl Iterator<Item = Row<'a>>, query: &str, sort: Sort) -> Vec<Row<'a>> {
    let mut rows: Vec<_> = rows.collect();
    let query = query.trim().to_lowercase();
    if !query.is_empty() {
        rows.retain(|row| row.title.to_lowercase().contains(&query));
    }
    // The stable sort keeps provider/file order for rows with the same or missing fields.
    match sort {
        Sort::Source => rows.sort_by_key(|row| (row.done, !row.scheduled)),
        Sort::Due => rows.sort_by_key(|row| (row.done, row.due.is_none(), row.due)),
        Sort::Newest => rows.sort_by_key(|row| (row.done, std::cmp::Reverse(row.created))),
    }
    rows
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Slot {
    Task(Key),
    CompletedSection,
}

fn anchored_offset(previous: &[Slot], slots: &[Slot], offset: f32) -> Option<f32> {
    if previous == slots || previous.is_empty() || offset < ROW_HEIGHT { return None; }
    let first = (offset / ROW_HEIGHT).floor() as usize;
    // If that row moved out of the filter, anchor the next surviving neighbor.
    let closest = (first..previous.len()).chain((0..first.min(previous.len())).rev())
        .find_map(|old| slots.iter().position(|key| key == &previous[old]).map(|new| (old, new)));
    closest.map(|(old, new)| (offset + (new as f32 - old as f32) * ROW_HEIGHT).max(0.0))
}

fn list_slots(items: &[Row<'_>], filter: Filter, expanded: bool) -> Vec<(Slot, Option<usize>)> {
    let pending = items.partition_point(|row| !row.done);
    let mut result = Vec::new();
    if filter != Filter::Completed {
        result.extend((0..pending).map(|i| (Slot::Task(items[i].key.clone()), Some(i))));
    }
    if pending < items.len() && filter != Filter::Completed {
        result.push((Slot::CompletedSection, None));
    }
    if filter == Filter::Completed || (filter == Filter::All && expanded) {
        result.extend((pending..items.len()).map(|i| (Slot::Task(items[i].key.clone()), Some(i))));
    }
    result
}

enum Action {
    Toggle(Key),
    Undo,
    Save,
    Delete(String),
}

enum Undo {
    Local { id: String, previous: Option<String>, current: Option<String> },
    Vivo { id: String, previous: bool },
}

enum Draft {
    Local {
        id: Option<String>,
        title: String,
        due: String,
        repeat: u8,
    },
    Vivo(String),
}

impl Draft {
    fn local(item: Option<&TodoItem>) -> Self {
        Self::Local {
            id: item.map(|item| item.id.clone()),
            title: item.map_or_else(String::new, |item| item.text.clone()),
            due: item.and_then(|item| item.due.clone()).unwrap_or_default(),
            repeat: item.map_or(0, |item| item.repeat),
        }
    }
}

#[derive(Default)]
pub(crate) struct Manager {
    pub open: bool,
    focus: bool,
    query: String,
    filter: Filter,
    sort: Sort,
    expanded: bool,
    draft: Option<Draft>,
    confirm_delete: Option<String>,
    undo: Option<Undo>,
    notice: String,
    previous_slots: Vec<Slot>,
    offset: f32,
    preview_feedback_until: f64,
    preview_count: usize,
}

impl Manager {
    pub fn open(&mut self) {
        self.open = true;
        self.focus = true;
    }

    fn update_vivo_undo(&mut self, confirmed: Option<&[Item]>) {
        let (Some(Undo::Vivo { id, .. }), Some(items)) = (&self.undo, confirmed) else { return; };
        self.notice = match items.iter().find(|item| &item.id == id) {
            Some(item) if item.done == Some(true) => "已在 vivo 完成",
            None => "待办已从 vivo 删除",
            Some(_) => return,
        }.into();
        self.undo = None;
    }

    fn edit(&mut self, key: &Key, local: &TodoList) {
        self.notice.clear();
        self.confirm_delete = None;
        self.draft = match key {
            Key::Local(id) => local.by_id(id).map(|task| Draft::local(Some(task))),
            Key::Vivo(id) => Some(Draft::Vivo(id.clone())),
        };
    }

    fn draw_draft(&mut self, ui: &mut Ui, vivo: &Feed) -> Option<Action> {
        let draft = self.draft.as_mut()?;
        let mut action = None;
        let mut close = false;
        egui::Frame::group(ui.style()).show(ui, |ui| match draft {
            Draft::Local { id, title, due, repeat } => {
                ui.strong(if id.is_some() { "编辑本机待办" } else { "新建本机待办" });
                ui.add(TextEdit::singleline(title).hint_text("任务标题").desired_width(f32::INFINITY));
                ui.horizontal_wrapped(|ui| {
                    ui.label("提醒");
                    ui.add(TextEdit::singleline(due).hint_text("YYYY-MM-DD HH:MM 或 HH:MM").desired_width(210.0));
                    if ui.button("清除提醒").clicked() { due.clear(); }
                    
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("每周重复");
                    for (index, name) in WEEKDAY_NAMES.iter().enumerate() {
                        let mut checked = *repeat & (1 << index) != 0;
                        if ui.checkbox(&mut checked, *name).changed() { *repeat ^= 1 << index; }
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("保存").clicked() { action = Some(Action::Save); }
                    if ui.button("取消").clicked() { close = true; }
                });
            }
            Draft::Vivo(id) => {
                if let Some(item) = vivo.items().iter().find(|item| item.id == *id) {
                    ui.strong("vivo 待办");
                    ui.add(Label::new(&item.text).truncate()).on_hover_text(&item.text);
                    ui.label("请在 vivo 日历或办公套件中编辑标题、提醒或删除此待办。");
                    if vivo.local_done(id) && item.done != Some(true) {
                        ui.label("完成状态：仅电脑端完成");
                    }
                } else {
                    ui.label("该 vivo 待办已经移除。");
                }
                if ui.button("关闭").clicked() { close = true; }
            }
        });
        if close { self.draft = None; }
        action
    }

    fn draw_row(ui: &mut Ui, row: &Row<'_>) -> (bool, bool, bool) {
        let mut result = (false, false, false);
        ui.push_id(&row.key, |ui| {
            let width = ui.available_width();
            ui.allocate_ui_with_layout(egui::vec2(width, ROW_HEIGHT), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let mut checked = row.done;
                let completion = ui.add_enabled(row.changeable, egui::Checkbox::new(&mut checked, ""))
                    .on_hover_text(if row.done { "撤销完成" } else { "标记完成" });
                // A completed row often disappears. Do not accept the second click on its replacement.
                result.0 = completion.changed() && !completion.double_clicked();
                let can_delete = matches!(row.key, Key::Local(_));
                let source = if can_delete { "本机" } else { "vivo" };
                let detail = if !can_delete { meta_label(row) } else if row.scheduled { "无提醒" } else { "今天无需执行" };
                let text_width = (ui.available_width() - if can_delete { 112.0 } else { 62.0 }).max(36.0);
                ui.allocate_ui_with_layout(egui::vec2(text_width, 39.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(text_width);
                    ui.add(Label::new(row.title).truncate()).on_hover_text(row.title);
                    let meta = row.reminder.as_ref().map(|reminder| format!("提醒 {reminder}"));
                    let desc = format!("{source} · {}", meta.as_deref().unwrap_or(detail));
                    ui.add(Label::new(RichText::new(desc).size(13.0).weak()).truncate());
                });
                result.1 = ui.add(Button::new(if can_delete { "编辑" } else { "详情" })).clicked();
                if can_delete { result.2 = ui.button("删除").clicked(); }
            });
        });
        result
    }

    fn draw(&mut self, ui: &mut Ui, local: &TodoList, vivo: &Feed, today: &str) -> Option<Action> {
        let mut action = None;
        ui.horizontal(|ui| {
            ui.heading("待办管理");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("＋ 新建待办").clicked() {
                    self.draft = Some(Draft::local(None));
                    self.confirm_delete = None;
                    self.notice.clear();
                }
            });
        });
        if vivo.enabled() {
            let detail = vivo.sync_time().map(|time| format!(" · 最后更新 {time}")).unwrap_or_default();
            ui.label(RichText::new(format!("vivo · {}{detail}", vivo.status())).size(13.0).weak());
            if vivo.overlay_error() { ui.label("电脑端完成状态文件无法读取或保存"); }
        }
        ui.add_space(8.0);
        ui.add(TextEdit::singleline(&mut self.query).hint_text("搜索任务标题").desired_width(f32::INFINITY));
        let items = visible_rows(rows(local, vivo, today), &self.query, self.sort);
        let pending = items.partition_point(|row| !row.done);
        let completed = items.len() - pending;
        ui.horizontal_wrapped(|ui| {
            for (value, label) in [
                (Filter::All, "全部".to_owned()),
                (Filter::Pending, format!("未完成 {pending}")),
                (Filter::Completed, format!("已完成 {completed}")),
            ] {
                ui.selectable_value(&mut self.filter, value, label);
            }
            egui::ComboBox::from_id_salt("todo-sort").selected_text(match self.sort {
                Sort::Source => "原顺序", Sort::Due => "到期时间", Sort::Newest => "创建时间",
            }).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.sort, Sort::Source, "原顺序");
                ui.selectable_value(&mut self.sort, Sort::Due, "到期时间");
                ui.selectable_value(&mut self.sort, Sort::Newest, "创建时间");
            });
        });
        ui.separator();

        if let Some(next) = self.draw_draft(ui, vivo) { action = Some(next); }
        if let Some(id) = self.confirm_delete.clone() {
            if let Some(item) = local.by_id(&id) {
                ui.horizontal(|ui| {
                    if ui.button("确认删除").clicked() { action = Some(Action::Delete(id)); }
                    if ui.button("取消").clicked() { self.confirm_delete = None; }
                    ui.add(Label::new(format!("删除本机待办「{}」？", item.text)).truncate());
                });
            } else { self.confirm_delete = None; }
        }
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 27.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            if completed > 0 && self.filter != Filter::Completed {
                let open = self.filter == Filter::All && self.expanded;
                let label = if open { "收起已完成" } else { "展开已完成" };
                if ui.button(label).clicked() {
                    self.filter = Filter::All;
                    self.expanded = !open;
                }
            }
            if self.undo.is_some() && ui.button("撤销上次完成操作").clicked() { action = Some(Action::Undo); }
            if !self.notice.is_empty() { ui.add(Label::new(&self.notice).truncate()); }
        });

        let segments = list_slots(&items, self.filter, self.expanded);
        let keys: Vec<_> = segments.iter().map(|(key, _)| key.clone()).collect();
        if !segments.iter().any(|(_, index)| index.is_some()) {
            ui.label(match self.filter {
                Filter::Completed => "没有符合条件的已完成任务",
                _ => "没有符合条件的未完成任务",
            });
        }

        // Fixed-height virtual rows keep scrolling independent of data refresh and other viewports.
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut area = ScrollArea::vertical().id_salt("todo-management-list").auto_shrink([false; 2]);
        if let Some(offset) = anchored_offset(&self.previous_slots, &keys, self.offset) {
            area = area.vertical_scroll_offset(offset);
        }
        let output = area.show_rows(ui, ROW_HEIGHT, segments.len(), |ui, range| {
            for index in range {
                if let Some(item_index) = segments[index].1 {
                    let row = &items[item_index];
                    let (toggle, edit, delete) = Self::draw_row(ui, row);
                    if toggle { action = Some(Action::Toggle(row.key.clone())); }
                    if edit { self.edit(&row.key, local); }
                    if delete {
                        if let Key::Local(id) = &row.key {
                            self.draft = None;
                            self.confirm_delete = Some(id.clone());
                        }
                    }
                } else {
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), ROW_HEIGHT), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let open = self.filter == Filter::All && self.expanded;
                        let caption = format!("{} 已完成 {}", if open { "▾" } else { "▸" }, items.len() - pending);
                        if ui.button(caption).clicked() {
                            self.filter = Filter::All;
                            self.expanded = !open;
                        }
                    });
                }
            }
        });
        self.previous_slots = keys;
        self.offset = output.state.offset.y;
        action
    }
}

fn draw_preview_tasks(c: &Card, items: &[Row<'_>]) -> Option<Key> {
    let area = preview_task_area(items.len());
    if items.is_empty() {
        c.fill(area.left(), area.top(), area.width(), area.height(), 12.0, theme::CARD);
        c.centered_text(area.center().x, area.center().y, "没有未完成待办",
            size::BODY, W::Regular, theme::GRAY, H::Center);
        return None;
    }

    let gap = 8.0;
    let width = (area.width() - gap) / 2.0;
    let (left, right) = items.split_at(items.len().div_ceil(2));
    let mut selected = None;
    for (x, column) in [(area.left(), left), (area.left() + width + gap, right)] {
        if column.is_empty() { continue; }
        c.fill(x, area.top(), width, area.height(), 12.0, theme::CARD);
        for (index, row) in column.iter().enumerate() {
            let y = 48.0 + PREVIEW_ROW_PITCH * index as f32;
            let check_x = x + 17.0;
            let ink = if row.changeable { theme::WHITE } else { theme::GRAY };
            c.ring(check_x, y, 6.0, 1.3, ink);
            let hit = c.hit(x + 5.0, y - 11.0, 23.0, 22.0, ("todo-preview-complete", &row.key));
            if row.changeable && hit.hovered() {
                paint::check(c, check_x, y, 7.0, 1.0, 1.35, ink);
            }
            let is_vivo = matches!(row.key, Key::Vivo(_));
            let hint = if !row.changeable { "当前无法标记完成" }
                else if is_vivo { "仅电脑端完成" } else { "标记完成" };
            let hit = hit.on_hover_text(hint);
            if row.changeable && hit.clicked() && !hit.double_clicked() {
                selected = Some(row.key.clone());
            }

            let title_x = x + 30.0;
            let title_width = width - if is_vivo { 60.0 } else { 40.0 };
            let title = c.fit(row.title, size::BODY, W::Regular, title_width);
            c.centered_text(title_x, y, &title, size::BODY, W::Regular, theme::WHITE, H::Left);
            if title != row.title {
                c.hit(title_x, y - 10.0, title_width, 20.0, ("todo-preview-title", &row.key)).on_hover_text(row.title);
            }
            if is_vivo {
                c.centered_text(x + width - 8.0, y, "vivo", size::TINY, W::Regular, theme::GRAY, H::Right);
            }
        }
    }
    selected
}

fn meta_label(row: &Row<'_>) -> &'static str {
    if row.computer_only { "仅电脑端完成" }
    else if row.done { "已在 vivo 完成" }
    else if !row.changeable { "完成状态暂不可操作" }
    else { "提醒时间未同步" }
}

fn set_local_done(list: &mut TodoList, id: &str, value: Option<String>) -> Result<(), &'static str> {
    let item = list.by_id_mut(id).ok_or("这条本机待办已移除")?;
    let previous = std::mem::replace(&mut item.done_on, value);
    if list.try_save().is_err() {
        list.by_id_mut(id).unwrap().done_on = previous;
        return Err("无法保存本机待办");
    }
    Ok(())
}

impl App {
    pub(crate) fn open_local_todo_in_manager(&mut self, id: &str) {
        self.open_todo_manager();
        self.todo_manager.edit(&Key::Local(id.to_owned()), &self.todos);
    }

    pub fn todo_manager_is_open(&self) -> bool { self.todo_manager.open }

    pub fn todo_manager_ui(&mut self, ctx: &egui::Context) {
        if !self.todo_manager.open { return; }
        self.vivo_todos.poll(self.t);
        self.todo_manager.update_vivo_undo(self.vivo_todos.confirmed_items());
        ctx.request_repaint_after(Duration::from_secs(2));
        let id = egui::ViewportId::from_hash_of("todo-management");
        let mut action = None;
        ctx.show_viewport_immediate(id, egui::ViewportBuilder::default()
            .with_title("岛仔待办管理").with_icon(theme::app_icon())
            .with_inner_size([650.0, 610.0]).with_min_inner_size([440.0, 365.0]), |ctx, _| {
            if ctx.input(|i| i.viewport().close_requested()) {
                self.todo_manager.open = false;
                return;
            }
            if std::mem::take(&mut self.todo_manager.focus) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            let dark = self.settings.settings_theme.dark(crate::settings_theme::system_dark(ctx));
            let original_style = ctx.style();
            let mut style = (*original_style).clone();
            style.visuals = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
            ctx.set_style(style);
            ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if dark { egui::SystemTheme::Dark } else { egui::SystemTheme::Light }));
            egui::CentralPanel::default().frame(egui::Frame::central_panel(&ctx.style()).inner_margin(18)).show(ctx, |ui| {
                action = self.todo_manager.draw(ui, &self.todos, &self.vivo_todos, &self.today);
            });
            ctx.set_style(original_style);
        });
        if let Some(action) = action {
            let today = self.today.clone();
            self.apply_todo_action(action, &today);
            ctx.request_repaint_of(id);
            ctx.request_repaint();
        }
    }

    fn apply_todo_action(&mut self, action: Action, today: &str) {
        let result = match action {
            Action::Toggle(key) => self.toggle_todo(key, today),
            Action::Undo => self.undo_todo(),
            Action::Save => self.save_todo_draft(today),
            Action::Delete(id) => self.delete_local_todo(&id),
        };
        self.todo_manager.notice = result.unwrap_or_else(|error| error).into();
    }

    fn toggle_todo(&mut self, key: Key, today: &str) -> Result<&'static str, &'static str> {
        match key {
            Key::Local(id) => {
                let item = self.todos.by_id(&id).ok_or("这条本机待办已移除")?;
                if !item.scheduled_on(today) && !item.done_for(today) { return Err("这条重复待办今天无需执行"); }
                let previous = item.done_on.clone();
                let current = (!item.done_for(today)).then(|| today.to_owned());
                set_local_done(&mut self.todos, &id, current.clone())?;
                let complete = current.is_some();
                self.todo_manager.undo = Some(Undo::Local { id, previous, current });
                Ok(if complete { "已完成本机待办" } else { "已恢复为未完成" })
            }
            Key::Vivo(id) => {
                let previous = self.vivo_todos.local_done(&id);
                self.vivo_todos.set_local_done(&id, !previous)?;
                self.todo_manager.undo = Some(Undo::Vivo { id, previous });
                Ok(if previous { "已撤销电脑端完成状态" } else { "仅电脑端完成 · vivo 未更改" })
            }
        }
    }

    fn undo_todo(&mut self) -> Result<&'static str, &'static str> {
        let Some(undo) = self.todo_manager.undo.as_ref() else { return Ok(""); };
        let result = match undo {
            Undo::Local { id, previous, current } => {
                let item = self.todos.by_id(id).ok_or("这条本机待办已移除")?;
                if &item.done_on != current { return Err("待办已改变，无法撤销"); }
                set_local_done(&mut self.todos, id, previous.clone())
            }
            Undo::Vivo { id, previous } => self.vivo_todos.set_local_done(id, *previous),
        };
        self.todo_manager.undo = None;
        result.map(|_| "已撤销上次完成操作")
    }

    fn save_todo_draft(&mut self, today: &str) -> Result<&'static str, &'static str> {
        let Some(Draft::Local { id, title, due, repeat }) = &self.todo_manager.draft else { return Ok(""); };
        let title = title.trim();
        if title.is_empty() { return Err("请填写任务标题"); }
        let due = if due.trim().is_empty() { None } else {
            Some(crate::extras::parse_due(due, today).ok_or("提醒时间应为 HH:MM 或 YYYY-MM-DD HH:MM")?)
        };
        let mut next = self.todos.clone();
        if let Some(id) = id {
            let item = next.by_id_mut(id).ok_or("这条本机待办已移除")?;
            if item.repeat != *repeat { item.done_on = None; }
            if item.due != due || item.repeat != *repeat {
                item.reminded = false;
                item.reminded_on = None;
            }
            item.text = title.into();
            item.due = due;
            item.repeat = *repeat;
        } else {
            next.items.insert(0, TodoItem { due, repeat: *repeat, ..TodoItem::new(title) });
        }
        next.try_save().map_err(|_| "无法保存本机待办")?;
        self.todos = next;
        self.todo_manager.draft = None;
        Ok("已保存本机待办")
    }

    fn delete_local_todo(&mut self, id: &str) -> Result<&'static str, &'static str> {
        let mut next = self.todos.clone();
        let index = next.items.iter().position(|item| item.id == id).ok_or("这条本机待办已移除")?;
        next.items.remove(index);
        next.try_save().map_err(|_| "无法删除本机待办")?;
        self.todos = next;
        self.todo_manager.confirm_delete = None;
        if matches!(&self.todo_manager.undo, Some(Undo::Local { id: previous, .. }) if previous == id) {
            self.todo_manager.undo = None;
        }
        Ok("已删除本机待办")
    }

    pub(crate) fn uses_todo_preview(&self) -> bool {
        self.vivo_todos.enabled() && !self.is_editing()
    }

    pub(crate) fn prepare_todo_preview(&mut self, env: &Env) {
        self.vivo_todos.poll(env.t);
        let local = self.todos.items.iter().filter(|item| !item.done_for(&env.today)).map(|_| ());
        let vivo = self.vivo_todos.items().iter().filter(|item| {
            item.done != Some(true) && !self.vivo_todos.local_done(&item.id)
        }).map(|_| ());
        self.todo_manager.preview_count = local.chain(vivo).take(PREVIEW_TASK_LIMIT).count();
    }

    pub(crate) fn todo_preview_height(&self) -> f32 {
        crate::app::PH + preview_extra_height(self.todo_manager.preview_count)
    }

    pub(crate) fn todo_preview_task_area(&self) -> egui::Rect {
        preview_task_area(self.todo_manager.preview_count)
    }

    pub(crate) fn todo_preview(&mut self, c: &Card, env: &Env) {
        self.vivo_todos.poll(env.t);
        self.todo_manager.update_vivo_undo(self.vivo_todos.confirmed_items());
        c.ui.ctx().request_repaint_after(Duration::from_secs(2));
        let items: Vec<_> = rows(&self.todos, &self.vivo_todos, &env.today)
            .filter(|row| !row.done).take(PREVIEW_TASK_LIMIT).collect();
        let mut action = draw_preview_tasks(c, &items).map(Action::Toggle);
        let footer = preview_task_area(items.len()).bottom() + 4.0;
        let footer_center = footer + 13.5;
        let (open, label) = capsule(c, 41.0, footer, 132.0, 27.0, "todo-manager-open", theme::BTN, theme::BTN_HOVER);
        label.centered_text(107.0, footer_center, "展开全部待办", size::BODY, W::Regular, theme::WHITE, H::Center);
        if open.clicked() { self.todo_manager.open(); }

        if env.t < self.todo_manager.preview_feedback_until {
            let can_undo = self.todo_manager.undo.is_some();
            let available = if can_undo { 118.0 } else { 164.0 };
            let notice = &self.todo_manager.notice;
            let text = c.fit(notice, size::SMALL, W::Regular, available);
            c.centered_text(213.0, footer_center, &text, size::SMALL, W::Regular, theme::GRAY, H::Left);
            if can_undo {
                let (button, label) = capsule(c, 337.0, footer + 3.0, 40.0, 21.0, "todo-preview-undo", theme::BTN, theme::BTN_HOVER);
                label.centered_text(357.0, footer_center, "撤销", size::SMALL, W::Regular, theme::WHITE, H::Center);
                if button.on_hover_text(notice).clicked() {
                    action = Some(Action::Undo);
                }
            }
        }
        if let Some(action) = action {
            self.apply_todo_action(action, &env.today);
            self.todo_manager.preview_feedback_until = env.t + 6.0;
            c.ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn todo_preview_renders_up_to_four_items_per_column_and_reserves_footer_space() {
        let feed = Feed::default();
        for (pending, height) in [(4, 140.0), (6, 165.0), (9, 190.0)] {
            let mut local = TodoList::parse("x|2026-11-20|Already done");
            local.items.extend((0..pending).map(|i| TodoItem::new(format!("Task {i}"))));
            let items: Vec<_> = rows(&local, &feed, "2026-11-20")
                .filter(|row| !row.done).take(PREVIEW_TASK_LIMIT).collect();
            let context = egui::Context::default();
            let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(420.0, height));
            let output = context.run(egui::RawInput { screen_rect: Some(view), ..Default::default() }, |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    assert!(draw_preview_tasks(&Card::new(ui, view.min, view), &items).is_none());
                });
            });
            let titles: Vec<_> = output.shapes.iter().filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some((text.galley.text(), text.pos.x)),
                _ => None,
            }).collect();
            let visible = pending.min(8);
            assert_eq!(titles.len(), visible);
            for (i, (title, x)) in titles.into_iter().enumerate() {
                assert_eq!(title, format!("Task {i}"));
                assert_eq!(x, if i < visible.div_ceil(2) { 71.0 } else { 243.0 });
            }
            assert_eq!(crate::app::PH + preview_extra_height(items.len()), height);
            assert_eq!(height - (preview_task_area(items.len()).bottom() + 4.0 + 27.0), 17.0);
        }
    }

    #[test]
    fn filters_and_searches_two_ten_one_hundred_and_two_hundred_rows() {
        for count in [2, 10, 100, 200] {
            let mut local = TodoList::default();
            for number in 0..count {
                let mut task = TodoItem::new(if number % 2 == 0 { "Two names" } else { "Other" });
                if number % 2 == 0 { task.done_on = Some("2026-11-20".into()); }
                local.items.push(task);
            }
            let feed = Feed::default();
            let items = visible_rows(rows(&local, &feed, "2026-11-20"), "", Sort::Source);
            assert_eq!(list_slots(&items, Filter::Pending, false).len(), count / 2 + 1);
            assert_eq!(list_slots(&items, Filter::All, true).len(), count + 1);
            assert_eq!(list_slots(&items, Filter::Completed, true).len(), count / 2);
            let hits = visible_rows(rows(&local, &feed, "2026-11-20"), " TWO ", Sort::Source);
            assert_eq!(hits.len(), count / 2);
            assert!(hits.windows(2).all(|rows| rows[0].key != rows[1].key));
        }
    }

    #[test]
    fn vivo_completion_or_deletion_replaces_obsolete_local_undo_only_after_confirmation() {
        let undo = || Some(Undo::Vivo { id: "tested".into(), previous: false });
        let mut manager = Manager { undo: undo(), notice: "仅电脑端完成".into(), ..Default::default() };
        let mut items = [
            Item { id: "tested".into(), text: "相同标题".into(), done: Some(false) },
            Item { id: "other".into(), text: "相同标题".into(), done: Some(true) },
        ];
        manager.update_vivo_undo(None);
        manager.update_vivo_undo(Some(&items));
        assert!(manager.undo.is_some());
        assert_eq!(manager.notice, "仅电脑端完成");
        items[0].done = None;
        manager.update_vivo_undo(Some(&items));
        assert!(manager.undo.is_some());
        items[0].done = Some(true);
        manager.update_vivo_undo(Some(&items));
        assert!(manager.undo.is_none());
        assert_eq!(manager.notice, "已在 vivo 完成");

        manager.undo = undo();
        manager.update_vivo_undo(Some(&items[1..]));
        assert!(manager.undo.is_none());
        assert_eq!(manager.notice, "待办已从 vivo 删除");
    }

    #[test]
    fn sorts_dates_and_preserves_order_for_missing_fields() {
        let mut local = TodoList::parse("legacy A\nlegacy B");
        let recent = TodoItem { created_at: Some(20), due: Some("2026-12-01 14:20".into()), ..TodoItem::new("Recent") };
        let earlier = TodoItem { created_at: Some(10), due: Some("2026-11-25 13:30".into()), ..TodoItem::new("Earlier") };
        local.items.extend([recent, earlier]);
        let feed = Feed::default();
        for (sort, expected) in [
            (Sort::Due, ["Earlier", "Recent", "legacy A", "legacy B"]),
            (Sort::Newest, ["Recent", "Earlier", "legacy A", "legacy B"]),
        ] {
            let ordered = visible_rows(rows(&local, &feed, "2026-11-20"), "", sort);
            assert_eq!(ordered.iter().map(|row| row.title).collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn scroll_anchor_survives_insertions_and_deletions() {
        let slot = |name: &str| Slot::Task(Key::Vivo(name.into()));
        let old = vec![slot("a"), slot("b"), slot("c"), slot("d"), slot("e")];
        let inserted = vec![slot("new"), slot("a"), slot("b"), slot("c"), slot("d"), slot("e")];
        assert_eq!(anchored_offset(&old, &inserted, 107.0), Some(157.0));
        let replaced = vec![slot("a"), slot("b"), slot("d"), slot("e")];
        assert_eq!(anchored_offset(&old, &replaced, 107.0), Some(57.0));
        assert_eq!(anchored_offset(&old, &old, 107.0), None);
    }

    #[test]
    fn native_render_only_paints_visible_rows_in_a_two_hundred_item_list() {
        let mut manager = Manager::default();
        let mut todos = TodoList::default();
        for index in 0..200 {
            todos.items.push(TodoItem::new(format!("viewport-task-{index:03}")));
        }
        let context = egui::Context::default();
        let output = context.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(580.0, 540.0))),
            ..Default::default()
        }, |context| {
            egui::CentralPanel::default().show(context, |ui| {
                manager.draw(ui, &todos, &Feed::default(), "2026-11-20");
            });
        });
        let visible = output.shapes.iter().filter(|shape| match &shape.shape {
            egui::Shape::Text(text) => text.galley.text().starts_with("viewport-task-"),
            _ => false,
        }).count();
        assert!((2..20).contains(&visible), "expected a viewport of rows, painted {visible}");
    }
}
