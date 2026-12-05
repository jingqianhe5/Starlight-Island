//! 岛内日程：左侧月历，右侧按时间排列邮件邀请与工作日程。
use crate::{app::{App, Cmd, Env, CALENDAR_PAGE}, calendar, mail, paint::{self,Card,H}, theme::{self,W}};
use chrono::{Datelike, NaiveDate};
use eframe::egui::{self,Color32};

pub(crate) struct State {
    pub month: NaiveDate,
    pub day: NaiveDate,
    pub loaded: Option<NaiveDate>,
    pub events: Vec<mail::Meeting>,
    pub loading: bool,
    pub error: String,
    pub warning:String,
    pub focus: Option<String>,
    pub scroll_to_focus: bool,
    pub first: usize,
    pub show_ended: bool,
}
impl Default for State {
    fn default() -> Self {
        let day=chrono::Local::now().date_naive();
        Self { month:calendar::month_start(day), day, loaded:None, events:vec![], loading:false,
            error:String::new(), warning:String::new(), focus:None, scroll_to_focus:false, first:0, show_ended:false }
    }
}

fn event_day(event:&mail::Meeting)->Option<NaiveDate> {
    chrono::DateTime::from_timestamp(event.start,0).map(|at|at.with_timezone(&chrono::Local).date_naive())
}

fn event_days(event:&mail::Meeting)->Option<(NaiveDate,NaiveDate)> {
    let start=event_day(event)?;
    let last=event.end.and_then(|end|chrono::DateTime::from_timestamp(end-1,0)).map(|at|at.with_timezone(&chrono::Local).date_naive()).unwrap_or(start);
    Some((start,last))
}

fn occurs_on(event:&mail::Meeting,day:NaiveDate)->bool {
    let Some((start,last))=event_days(event) else{return false;};
    start<=day && day<=last
}

#[derive(Clone,Copy,PartialEq,Eq)]
pub(crate) enum Source<'a> { Calendar(Option<calendar::Provider>), Mail(&'a str), Local }
impl Source<'_> {
    fn icon_key(self)->&'static str {
        match self {Self::Calendar(Some(provider))=>provider.key(),Self::Calendar(None)=>"calendar",Self::Mail(_)=>"mail",Self::Local=>"local"}
    }
    fn label(self)->String {
        match self {Self::Calendar(provider)=>provider.map(|p|p.label()).unwrap_or("工作日历").to_string(),Self::Mail(account)=>format!("邮件 · {account}"),Self::Local=>"本机日程".into()}
    }
    fn color(self)->Color32 {
        match self {
            Self::Calendar(Some(calendar::Provider::WeCom))=>Color32::from_rgb(105,208,157),
            Self::Calendar(Some(calendar::Provider::DingTalk))=>Color32::from_rgb(77,192,242),
            Self::Calendar(Some(calendar::Provider::ICloud))=>Color32::from_rgb(255,105,97),
            Self::Calendar(_)=>Color32::from_rgb(112,162,255),
            Self::Mail(_)=>Color32::from_rgb(199,168,255),
            Self::Local=>Color32::from_rgb(105,208,157),
        }
    }
}

pub(crate) fn marker_colors(sources:&[Source<'_>])->Vec<Color32> {
    let mut colors=Vec::new();
    for source in sources {
        let color=source.color();
        if !colors.contains(&color){colors.push(color);}
        if colors.len()==3{break;}
    }
    colors
}

pub(crate) struct Entry<'a> {pub event:&'a mail::Meeting,pub sources:Vec<Source<'a>>}
fn entry_key(event:&mail::Meeting)->String {
    if event.uid.is_empty(){format!("{}|{}",event.start,event.title.trim())}else{calendar::dedupe_key(event)}
}
pub(crate) fn has_ended(event:&mail::Meeting,now:i64)->bool {
    let end=event.end.or_else(||event.all_day.then(||event_day(event)?.succ_opt()?.and_hms_opt(0,0,0)?.and_local_timezone(chrono::Local).earliest().map(|at|at.timestamp())).flatten());
    end.unwrap_or(event.start.saturating_add(60))<=now
}

fn calendar_now(env:&Env)->i64{
    chrono::NaiveDateTime::parse_from_str(&format!("{} {}",env.today,env.clock),"%Y-%m-%d %H:%M:%S").ok()
            .and_then(|at|at.and_local_timezone(chrono::Local).earliest()).map(|at|at.timestamp()).unwrap_or_else(||chrono::Local::now().timestamp())
}

fn featured_index(events:&[Entry<'_>],focus:Option<&str>,now:i64)->Option<usize> {
    let eligible=|event:&mail::Meeting|!event.all_day && !has_ended(event,now);
    events.iter().position(|entry|eligible(entry.event) && focus==Some(entry_key(entry.event).as_str()))
        .or_else(||events.iter().enumerate().filter(|(_,entry)|eligible(entry.event)).min_by_key(|(_,entry)|(entry.event.start>now,entry.event.start)).map(|(i,_)|i))
}

fn event_status(event:&mail::Meeting,now:i64,today:NaiveDate)->String {
    let left=event.start-now;
    if left>0 {
        if event_day(event)!=Some(today){"待开始".into()}
        else if left<60{"即将开始".into()}
        else if left<3600{format!("{} 分钟后",(left+59)/60)}
        else{format!("{} 小时后",(left+3599)/3600)}
    }else if event.end.is_some_and(|end|end<=now){"已结束".into()}
    else if event.end.is_some(){"进行中".into()}
    else{"已开始".into()}
}
pub(crate) fn source_icon(c:&Card,source:Source<'_>,x:f32,y:f32,size:f32) {
    let rect=c.rect(x,y,size,size);
    let ding=matches!(source,Source::Calendar(Some(calendar::Provider::DingTalk)));
    let rect=if ding{
        c.fill(x,y,size,size,size*5.0/24.0,Color32::from_rgb(0,127,255));
        rect.shrink(rect.width()*0.1)
    }else{rect};
    let icon=match source {
        Source::Calendar(Some(calendar::Provider::DingTalk))=>egui::include_image!("../assets/calendar/dingtalk.svg"),
        Source::Calendar(Some(calendar::Provider::WeCom))=>egui::include_image!("../assets/calendar/wecom.svg"),
        Source::Mail(_)=>egui::include_image!("../assets/calendar/mail.svg"),
        Source::Calendar(Some(calendar::Provider::Feishu))=>egui::include_image!("../assets/calendar/feishu.svg"),
        _=>egui::include_image!("../assets/settings-icons/calendar-days.svg"),
    };
    let egui::ImageSource::Bytes{uri,bytes}=icon else{return};
    let pixels=(rect.width()*c.ui.ctx().pixels_per_point()).ceil() as u32;
    let icon=egui::Image::from_bytes(format!("{uri}/{pixels}.svg"),bytes);
    if let Ok(egui::load::TexturePoll::Ready{texture})=icon.fit_to_exact_size(rect.size()).load_for_size(c.ui.ctx(),rect.size()) {
        let tint=if matches!(source,Source::Calendar(None|Some(calendar::Provider::ICloud|calendar::Provider::Custom|calendar::Provider::Exchange))|Source::Local){source.color()}else{Color32::WHITE};
        c.painter.image(texture.id,rect,egui::Rect::from_min_max(egui::Pos2::ZERO,egui::pos2(1.0,1.0)),tint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn featured_calendar_excludes_ended_and_all_day_events() {
        let make=|uid:&str,start,end,all_day|mail::Meeting{uid:uid.into(),title:uid.into(),start,end:Some(end),all_day,at:String::new()};
        let events=[make("全天",0,86400,true),make("已结束",10,20,false),make("下一场",200,300,false),make("进行中",80,150,false)];
        let entries:Vec<_>=events.iter().map(|event|Entry{event,sources:vec![Source::Local]}).collect();
        assert_eq!(featured_index(&entries,None,100),Some(3));
        assert_eq!(featured_index(&entries,None,160),Some(2));
        assert_eq!(featured_index(&entries,Some(entry_key(&events[0]).as_str()),160),Some(2));
        assert_eq!(featured_index(&entries,None,400),None);
        assert!(has_ended(&events[1],20));
    }
    #[test]
    fn source_svg_rasterizes_at_notification_size_and_screen_scale() {
        for source in [Source::Mail("test"),Source::Calendar(Some(calendar::Provider::Feishu)),Source::Calendar(Some(calendar::Provider::WeCom))] {
        let ctx=egui::Context::default();egui_extras::install_image_loaders(&ctx);
        let raw=egui::RawInput{viewports:std::iter::once((egui::ViewportId::ROOT,egui::ViewportInfo{native_pixels_per_point:Some(2.0),..Default::default()})).collect(),..Default::default()};
        let output=ctx.run(raw,|ctx|{
            egui::CentralPanel::default().show(ctx,|ui|{
                let c=Card::new(ui,egui::Pos2::ZERO,ui.clip_rect());
                source_icon(&c,source,0.0,0.0,13.0);
                source_icon(&c,source,40.0,0.0,28.0);
            });
        });
        assert!(output.textures_delta.set.iter().any(|(_,delta)|delta.image.size()==[56,56]),"放大的通知图标必须按屏幕像素重新栅格化，不能拉伸小图：{:?}",output.textures_delta.set.iter().map(|(_,d)|d.image.size()).collect::<Vec<_>>());
        }
    }

    #[test]
    fn dingtalk_logo_rasterizes_at_screen_size_and_reuses_textures(){
        let ctx=egui::Context::default();egui_extras::install_image_loaders(&ctx);
        let frame=|ctx:&egui::Context|ctx.run(egui::RawInput{
            viewports:std::iter::once((egui::ViewportId::ROOT,egui::ViewportInfo{native_pixels_per_point:Some(2.0),..Default::default()})).collect(),..Default::default()
        },|ctx|{egui::CentralPanel::default().show(ctx,|ui|{
            let c=Card::new(ui,egui::Pos2::ZERO,ui.clip_rect());
            source_icon(&c,Source::Calendar(Some(calendar::Provider::DingTalk)),0.0,0.0,20.0);
            source_icon(&c.scaled(50.0,0.0,1.5),Source::Calendar(Some(calendar::Provider::DingTalk)),50.0,0.0,20.0);
        });});
        let first=frame(&ctx);let sizes=first.textures_delta.set.iter().map(|(_,delta)|delta.image.size()).collect::<Vec<_>>();
        assert!(sizes.contains(&[32,32]) && sizes.contains(&[48,48]),"图标应按实际物理像素过滤，而非直接缩小原始大图：{sizes:?}");
        let logo=first.textures_delta.set.iter().find_map(|(_,delta)|match &delta.image{egui::ImageData::Color(image) if image.size==[32,32]=>Some(image),_=>None}).unwrap();
        let rows=(0..32).filter(|y|logo.pixels[y*32..(y+1)*32].iter().any(|pixel|pixel.a()>=128)).collect::<Vec<_>>();
        assert!(rows.last().unwrap()-rows.first().unwrap()+1>=30,"钉钉标记不能因重复留白而缩小到丢失翅膀和闪电细节");
        let next=frame(&ctx);
        assert!(!next.textures_delta.set.iter().any(|(_,delta)|matches!(delta.image.size(),[32,32]|[48,48])),"不同显示尺寸应各自复用贴图，不能每帧重新上传");
    }
    #[test]
    fn date_markers_merge_repeat_sources_and_show_at_most_three_colors() {
        let feishu=Source::Calendar(Some(calendar::Provider::Feishu));
        let mail=Source::Mail("work@example.com");
        assert_eq!(marker_colors(&[feishu,mail,Source::Mail("other@example.com"),feishu]),vec![feishu.color(),mail.color()]);
        let colors=marker_colors(&[feishu,Source::Calendar(Some(calendar::Provider::DingTalk)),Source::Calendar(Some(calendar::Provider::WeCom)),mail]);
        assert_eq!(colors.len(),3);
        assert!(colors.iter().enumerate().all(|(i,color)|!colors[..i].contains(color)));
    }
}

impl App {
    pub(crate) fn calendar_scroll_max(&self,env:&Env)->usize{
        let now=calendar_now(env);
        let events:Vec<_>=self.calendar_entries(self.calendar.view.day).into_iter()
            .filter(|entry|self.calendar.view.show_ended || !has_ended(entry.event,now)).collect();
        let featured=featured_index(&events,self.calendar.view.focus.as_deref(),now).is_some();
        events.len().saturating_sub(usize::from(featured)+4)
    }

    pub(crate) fn mail_event_ignored(&self,event:&mail::Meeting)->bool {
        self.settings.ignored_mail_events.contains(&calendar::dedupe_key(event))
    }
    pub(crate) fn toggle_mail_event(&mut self,event:&mail::Meeting) {
        let key=calendar::dedupe_key(event);
        if self.mail_event_ignored(event){self.settings.ignored_mail_events.retain(|k|k!=&key);}
        else{self.settings.ignored_mail_events.push(key);}
        self.settings.save();
    }

    pub fn open_calendar(&mut self, meeting:Option<mail::Meeting>) {
        if let Some(meeting)=meeting {
            if let Some(day)=event_day(&meeting){self.select_calendar_day(day);}
            self.calendar.view.show_ended=has_ended(&meeting,chrono::Local::now().timestamp());
            self.calendar.view.focus=Some(entry_key(&meeting));
            self.calendar.view.scroll_to_focus=true;
        }
        self.show_page(CALENDAR_PAGE);
        self.request_calendar_month(false);
    }

    pub(crate) fn select_calendar_day(&mut self, day:NaiveDate) {
        let month=calendar::month_start(day);
        if month!=self.calendar.view.month {self.calendar.view.month=month;self.calendar.view.loading=false;self.calendar.view.error.clear();self.calendar.view.warning.clear();}
        self.calendar.view.day=day;
        self.calendar.view.show_ended=day<chrono::Local::now().date_naive();
        self.calendar.view.focus=None;
        self.calendar.view.scroll_to_focus=false;
        self.calendar.view.first=0;
        self.request_calendar_month(false);
    }

    pub(crate) fn request_calendar_month(&mut self, force:bool) {
        let has_accounts=!self.calendar_configs().is_empty();
        let view=&mut self.calendar.view;
        if !has_accounts || !force && (view.loaded==Some(view.month) || view.loading || !view.error.is_empty()){return;}
        view.loading=true;view.error.clear();view.warning.clear();
        for feed in &mut self.calendar.feeds {feed.month.loading=true;feed.month.error.clear();feed.month.warning.clear();}
        self.pending.push(Cmd::CalendarMonth(view.month));
    }

    pub(crate) fn calendar_work_events(&self, month:Option<NaiveDate>)->Vec<(&mail::Meeting,Option<calendar::Provider>)> {
        if self.calendar.feeds.is_empty() {
            let events=if month.is_some() && self.calendar.view.loaded==month {&self.calendar.view.events}else{&self.calendar.events};
            return events.iter().map(|event|(event,self.calendar.config.as_ref().map(|cfg|cfg.provider))).collect();
        }
        self.calendar.feeds.iter().flat_map(|feed|{
            let events=if month.is_some() && feed.month.loaded==month {&feed.month.events}else{&feed.events};
            events.iter().map(move |event|(event,Some(feed.config.provider)))
        }).collect()
    }

    pub(crate) fn calendar_entries(&self, day:NaiveDate)->Vec<Entry<'_>> {
        let work=self.calendar_work_events(Some(calendar::month_start(day))).into_iter().map(|(event,provider)|(event,Source::Calendar(provider)));
        let mail=self.mail.recent.iter().filter_map(|item|item.meeting.as_ref().filter(|event|!self.mail_event_ignored(event)).map(|event|(event,Source::Mail(item.account.as_str()))));
        let mut events:Vec<Entry<'_>>=vec![];
        let mut seen=std::collections::HashMap::<String,usize>::new();
        let local=self.calendar.local.iter().map(|entry|(&entry.event,Source::Local));
        for (event,source) in work.chain(mail).chain(local).filter(|(event,_)|occurs_on(event,day)) {
            let key=entry_key(event);
            if let Some(&index)=seen.get(&key) {
                let entry=&mut events[index];
                if !entry.sources.contains(&source){entry.sources.push(source);}
            }else{seen.insert(key,events.len());events.push(Entry{event,sources:vec![source]});}
        }
        events.sort_by(|a,b|(!a.event.all_day,a.event.start,&a.event.title,&a.event.uid).cmp(&(!b.event.all_day,b.event.start,&b.event.title,&b.event.uid)));
        events
    }

    pub(crate) fn page_calendar(&mut self, c: &Card, env: &Env) {
        let today = NaiveDate::parse_from_str(&env.today, "%Y-%m-%d")
            .unwrap_or_else(|_| chrono::Local::now().date_naive());
        let accent = Color32::from_rgb(255, 116, 108);
        let sky = Color32::from_rgb(106, 178, 255);

        // 顶栏左侧极简「日历」胶囊
        c.fill(37.0, 9.0, 54.0, 18.0, 8.0, Color32::from_rgba_unmultiplied(18, 22, 30, 175));
        source_icon(c, Source::Calendar(None), 43.0, 13.0, 10.0);
        c.centered_text(69.0, 18.0, "日历", 10.0, W::Semibold, theme::WHITE, H::Center);

        // 居中极简台历主卡片（深色半透烟熏底，确保纯白网页/Word 背景下文字依然清晰锐利）
        let (card_x, card_y, card_w, card_h) = (56.0, 38.0, 307.0, 166.0);
        let cx = card_x + card_w * 0.5;
        c.fill(card_x, card_y, card_w, card_h, 18.0, Color32::from_rgba_unmultiplied(15, 19, 27, 152));
        c.stroke(card_x, card_y, card_w, card_h, 18.0, 1.0, Color32::from_white_alpha(38));
        c.glow(cx, card_y + 78.0, 72.0, paint::alpha(sky, 0.12));

        // 左上角：小巧中文月份；右上角：星期几
        let month_name = [
            "一月", "二月", "三月", "四月", "五月", "六月",
            "七月", "八月", "九月", "十月", "十一月", "十二月",
        ][(today.month().saturating_sub(1) as usize).min(11)];
        let weekday = [
            "星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日",
        ][today.weekday().num_days_from_monday() as usize];
        c.text(card_x + 20.0, card_y + 24.0, month_name, 13.5, W::Bold, accent, H::Left);
        c.text(card_x + card_w - 20.0, card_y + 24.0, weekday, 12.5, W::Semibold, Color32::from_gray(242), H::Right);

        // 中央：超大号今日日期数字（配柔和阴影增强通透背景下的立体感与清晰度）
        let day_text = today.day().to_string();
        c.centered_text(cx, card_y + 84.0, &day_text, 84.0, W::Bold, Color32::from_black_alpha(95), H::Center);
        c.centered_text(cx, card_y + 82.0, &day_text, 84.0, W::Bold, theme::WHITE, H::Center);

        // 底部：传统干支农历小字（深色半透胶囊托底，如「丙午年十月廿七」）
        let lunar = chinese_lunar_string(today);
        let pill_w = (c.text_w(&lunar, 11.5, W::Semibold) + 28.0).clamp(116.0, 224.0);
        c.fill(cx - pill_w * 0.5, card_y + 132.0, pill_w, 22.0, 11.0, Color32::from_rgba_unmultiplied(10, 13, 20, 175));
        c.stroke(cx - pill_w * 0.5, card_y + 132.0, pill_w, 22.0, 11.0, 0.8, Color32::from_white_alpha(34));
        c.centered_text(cx, card_y + 143.0, &lunar, 11.5, W::Semibold, theme::WHITE, H::Center);
    }
}

/// 1900–2100 年公历转中国传统干支农历（格式如「丙午年十月廿七」）。
pub(crate) fn chinese_lunar_string(date: NaiveDate) -> String {
    const LUNAR_INFO: [u32; 201] = [
        0x04bd8,0x04ae0,0x0a570,0x054d5,0x0d260,0x0d950,0x16554,0x056a0,0x09ad0,0x055d2,
        0x04ae0,0x0a5b6,0x0a4d0,0x0d250,0x1d255,0x0b540,0x0d6a0,0x0ada2,0x095b0,0x14977,
        0x04970,0x0a4b0,0x0b4b5,0x06a50,0x06d40,0x1ab54,0x02b60,0x09570,0x052f2,0x04970,
        0x06566,0x0d4a0,0x0ea50,0x06e95,0x05ad0,0x02b60,0x186e3,0x092e0,0x1c8d7,0x0c950,
        0x0d4a0,0x1d8a6,0x0b550,0x056a0,0x1a5b4,0x025d0,0x092d0,0x0d2b2,0x0a950,0x0b557,
        0x06ca0,0x0b550,0x15355,0x04da0,0x0a5d0,0x14573,0x052d0,0x0a9a8,0x0e950,0x06aa0,
        0x0aea6,0x0ab50,0x04b60,0x0aae4,0x0a570,0x05260,0x0f263,0x0d950,0x05b57,0x056a0,
        0x096d0,0x04dd5,0x04ad0,0x0a4d0,0x0d4d4,0x0d250,0x0d558,0x0b540,0x0b5a0,0x195a6,
        0x095b0,0x049b0,0x0a974,0x0a4b0,0x0b27a,0x06a50,0x06d40,0x0af46,0x0ab60,0x09570,
        0x04af5,0x04970,0x064b0,0x074a3,0x0ea50,0x06b58,0x055c0,0x0ab60,0x096d5,0x092e0,
        0x0c960,0x0d954,0x0d4a0,0x0da50,0x07552,0x056a0,0x0abb7,0x025d0,0x092d0,0x0cab5,
        0x0a950,0x0b4a0,0x0baa4,0x0ad50,0x055d9,0x04ba0,0x0a5b0,0x15176,0x052b0,0x0a930,
        0x07954,0x06aa0,0x0ad50,0x05b52,0x04b60,0x0a6e6,0x0a4e0,0x0d260,0x0ea65,0x0d530,
        0x05aa0,0x076a3,0x096d0,0x04afb,0x04ad0,0x0a4d0,0x1d0b6,0x0d250,0x0d520,0x0dd45,
        0x0b5a0,0x056d0,0x055b2,0x049b0,0x0a577,0x0a4b0,0x0aa50,0x1b255,0x06d20,0x0ada0,
        0x14b63,0x09370,0x049f8,0x04970,0x064b0,0x168a6,0x0ea50,0x06b20,0x1a6c4,0x0aae0,
        0x0a2e0,0x0d2e3,0x0c960,0x0d557,0x0d4a0,0x0da50,0x05d55,0x056a0,0x0a6d0,0x055d4,
        0x052d0,0x0a9b8,0x0a950,0x0b4a0,0x0b6a6,0x0ad50,0x055a0,0x0aba4,0x0a5b0,0x052b0,
        0x0b273,0x06930,0x07337,0x06aa0,0x0ad50,0x14b55,0x04b60,0x0a570,0x054e4,0x0d160,
        0x0e968,0x0d520,0x0daa0,0x16aa6,0x056d0,0x04ae0,0x0a9d4,0x0a2d0,0x0d150,0x0f252,
        0x0d520,
    ];
    const GAN: [&str; 10] = ["甲", "乙", "丙", "丁", "戊", "己", "庚", "辛", "壬", "癸"];
    const ZHI: [&str; 12] = ["子", "丑", "寅", "卯", "辰", "巳", "午", "未", "申", "酉", "戌", "亥"];
    const MONTHS: [&str; 12] = ["正", "二", "三", "四", "五", "六", "七", "八", "九", "十", "冬", "腊"];
    const DAYS: [&str; 30] = [
        "初一","初二","初三","初四","初五","初六","初七","初八","初九","初十",
        "十一","十二","十三","十四","十五","十六","十七","十八","十九","二十",
        "廿一","廿二","廿三","廿四","廿五","廿六","廿七","廿八","廿九","三十",
    ];
    let leap_month = |y: usize| (LUNAR_INFO[y - 1900] & 0xf) as usize;
    let leap_days = |y: usize| {
        if leap_month(y) == 0 { 0 } else if (LUNAR_INFO[y - 1900] & 0x10000) != 0 { 30 } else { 29 }
    };
    let month_days = |y: usize, m: usize| -> i64 {
        if (LUNAR_INFO[y - 1900] & (0x10000 >> m)) != 0 { 30 } else { 29 }
    };
    let year_days = |y: usize| -> i64 {
        let info = LUNAR_INFO[y - 1900];
        let mut s = 348i64;
        let mut bit = 0x8000u32;
        while bit > 0x8 {
            if (info & bit) != 0 { s += 1; }
            bit >>= 1;
        }
        s + leap_days(y)
    };
    let Some(base) = NaiveDate::from_ymd_opt(1900, 1, 31) else {
        return String::new();
    };
    let mut offset = date.signed_duration_since(base).num_days();
    if offset < 0 {
        return String::new();
    }
    let mut y = 1900usize;
    while y < 2100 {
        let yd = year_days(y);
        if offset < yd { break; }
        offset -= yd;
        y += 1;
    }
    let leap = leap_month(y);
    let mut is_leap = false;
    let mut m = 1usize;
    while m <= 12 {
        let days = if leap > 0 && m == leap + 1 && !is_leap {
            m -= 1;
            is_leap = true;
            leap_days(y)
        } else {
            month_days(y, m)
        };
        if offset < days { break; }
        offset -= days;
        if is_leap && m == leap { is_leap = false; }
        m += 1;
    }
    let d = (offset as usize).min(29);
    let gz = format!("{}{}", GAN[(y - 4) % 10], ZHI[(y - 4) % 12]);
    let prefix = if is_leap { "闰" } else { "" };
    format!("{gz}年{prefix}{}月{}", MONTHS[(m - 1).min(11)], DAYS[d])
}

#[cfg(test)]
mod lunar_tests {
    use super::*;
    #[test]
    fn chinese_lunar_dates_match_known_calendar() {
        assert_eq!(chinese_lunar_string(NaiveDate::from_ymd_opt(2025, 1, 29).unwrap()), "乙巳年正月初一");
        assert_eq!(chinese_lunar_string(NaiveDate::from_ymd_opt(2026, 2, 17).unwrap()), "丙午年正月初一");
        assert_eq!(chinese_lunar_string(NaiveDate::from_ymd_opt(2026, 9, 25).unwrap()), "丙午年八月十五");
        assert_eq!(chinese_lunar_string(NaiveDate::from_ymd_opt(2026, 12, 5).unwrap()), "丙午年十月廿七");
    }
}
