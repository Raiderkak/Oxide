//! Vertical tab list with colour groups, shown to the left of the page.
use std::cell::{Cell, RefCell};
use wry::{raw_window_handle::HasWindowHandle, Rect, WebView};

const WIDTH: f64 = 220.0;

thread_local! {
    static PANEL: RefCell<Option<WebView>> = Default::default();
    static OPEN: Cell<bool> = Default::default();
    static LAST: RefCell<String> = RefCell::new("[],0".into());
}

pub fn width() -> f64 {
    if OPEN.get() { WIDTH } else { 0.0 }
}

pub fn set_bounds(bounds: Rect) {
    PANEL.with(|p| {
        if let Some(v) = p.borrow().as_ref() {
            let _ = v.set_bounds(bounds);
        }
    });
}

pub fn update(list: &serde_json::Value, active: usize) {
    let data = format!("{},{active}", list.to_string().replace("</", "<\\/"));
    PANEL.with(|p| {
        if let Some(v) = p.borrow().as_ref() {
            let _ = v.evaluate_script(&format!("setTabs({data})"));
        }
    });
    LAST.with(|l| *l.borrow_mut() = data);
}

/// Shows or hides the panel. It is only hidden, so groups last until the browser closes.
pub fn toggle(window: &impl HasWindowHandle, bounds: Rect, send: impl Fn(String) + 'static) {
    OPEN.set(!OPEN.get());
    PANEL.with(|p| {
        let mut p = p.borrow_mut();
        if let Some(v) = p.as_ref() {
            let _ = v.set_visible(OPEN.get());
            let _ = v.set_bounds(bounds);
            return;
        }
        let data = LAST.with(|l| l.borrow().clone());
        let html = format!("{PAGE}<script>setTabs({data})</script>");
        *p = crate::new_builder()
            .with_bounds(bounds)
            .with_html(html)
            .with_ipc_handler(move |req| send(req.body().to_string()))
            .build_as_child(window)
            .ok();
    });
}

const PAGE: &str = r##"<!doctype html><meta charset="utf-8"><style>
body{margin:0;padding:6px;background:#1d1d22;color:#eee;font:13px 'Segoe UI';user-select:none}
div,button{display:flex;align-items:center;gap:6px;border-radius:9px;padding:7px 9px}
.tab:hover{background:#ffffff14}.on{background:#ffffff24}
span{flex:1;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
i{width:4px;height:16px;border-radius:2px}h4{margin:10px 9px 4px;font-size:11px}
button{border:0;background:none;color:inherit;cursor:pointer}
</style><div id="list" style="display:block;padding:0"></div><button onclick="ipc.postMessage('new')">+ Новая вкладка</button>
<script>
const colors=['transparent','#ff5d5d','#ffb340','#41c972','#4aa3ff','#b57bff'];
const names=['','Красная','Оранжевая','Зелёная','Синяя','Фиолетовая'];
const group={};let tabs=[],active=0;
function setTabs(t,a){tabs=t;active=a;draw();}
function draw(){
  const list=document.getElementById('list');list.innerHTML='';let last=0;
  for(const t of [...tabs].sort((x,y)=>(group[x.id]||0)-(group[y.id]||0))){
    const g=group[t.id]||0;
    if(g!==last){const h=document.createElement('h4');h.textContent=names[g]+' группа';h.style.color=colors[g];list.append(h);last=g;}
    const d=document.createElement('div');d.className='tab'+(t.id===active?' on':'');
    d.innerHTML='<i></i><span></span><button title="Закрыть">×</button>';
    d.querySelector('i').style.background=colors[g];
    d.querySelector('span').textContent=t.title;d.title=t.title+'\nПравый клик: группа';
    d.onclick=()=>ipc.postMessage('select:'+t.id);
    d.querySelector('button').onclick=e=>{e.stopPropagation();ipc.postMessage('close:'+t.id);};
    d.oncontextmenu=e=>{e.preventDefault();group[t.id]=(g+1)%colors.length;draw();};
    list.append(d);
  }
}
</script>"##;
