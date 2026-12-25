//! Ruffle: the self-hosted Flash player, served from Lurt's own origin.
//!
//! ruffle.js and its WebAssembly core ride in the binary. A page asks Lurt for
//! them on our own scheme; the player then resolves its wasm relative to our
//! address, so the Flash content keeps the page's own origin and no third-party
//! server is asked for the engine. The player polyfills whatever Flash embed the
//! page already has: `<embed>`, `<object>`, `<iframe>` to a `.swf`.

use std::borrow::Cow;

use wry::http::{Request, Response};

pub const SCHEME: &str = "lurt-ruffle";

const JS: &str = include_str!("../assets/ruffle/ruffle.js");
const WASM: &[u8] = include_bytes!("../assets/ruffle/ruffle_web_bg.QDRSAAAZ.wasm");
const WASM_NAME: &str = "ruffle_web_bg.QDRSAAAZ.wasm";

/// The address the player lives at.
pub fn is_own(address: &str) -> bool {
    address.starts_with("https://lurt-ruffle.localhost")
}

/// Answer a request for the player. Unknown paths get 404; the player only
/// ever asks for its own two files.
pub fn serve(request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = request.uri().path();
    if path == "/ruffle.js" || path.ends_with("/ruffle.js") {
        return reply("application/javascript; charset=utf-8", JS.as_bytes());
    }
    if path.ends_with(WASM_NAME) {
        return reply("application/wasm", WASM);
    }
    Response::builder()
        .status(404)
        .body(Cow::Owned(Vec::new()))
        .unwrap_or_default()
}

fn reply(kind: &'static str, body: &'static [u8]) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(200)
        .header("Content-Type", kind)
        .header("Access-Control-Allow-Origin", "*")
        .body(Cow::Borrowed(body))
        .unwrap_or_default()
}

/// The document-start script that loads the player onto a web page. Empty when
/// the setting is off, so a switched-off tab never asks for the engine at all.
///
/// Old Flash-era sites gate the game behind their own capability checks before
/// Ruffle ever gets to see the embed: they sniff the UA for Edge/Edg, look up
/// a `Shockwave Flash` plugin / mime entry, or call a `checkflash()` method the
/// SWF exposes through ExternalInterface. None of those exist in a modern
/// WebView2, so the site swaps the game frame for a "no Flash" notice. The
/// preamble below fakes just enough of the old Flash environment for those
/// checks to pass; the player polyfills the real embed after that.
pub fn loader(on: bool) -> String {
    if !on {
        return String::new();
    }
    "\
(()=>{try{\
try{var ua=navigator.userAgent.replace(/\\bEdge\\/[\\d.]+/i,'').replace(/\\bEdg\\/[\\d.]+/i,'').replace(/\\s+/g,' ').trim();Object.defineProperty(navigator,'userAgent',{get:function(){return ua},configurable:true});}catch(e){}\
try{var av=navigator.appVersion.replace(/\\bEdge\\/[\\d.]+/i,'').replace(/\\bEdg\\/[\\d.]+/i,'');Object.defineProperty(navigator,'appVersion',{get:function(){return av},configurable:true});}catch(e){}\
var swf=null;\
try{if(!navigator.plugins['Shockwave Flash']){swf={name:'Shockwave Flash',filename:'NPSWF32.dll',description:'Shockwave Flash 34.0.0.277',length:1};Object.defineProperty(navigator.plugins,'Shockwave Flash',{value:swf,configurable:true});var mime={type:'application/x-shockwave-flash',suffixes:'swf',description:'Shockwave Flash',enabledPlugin:swf};Object.defineProperty(navigator.plugins,'application/x-shockwave-flash',{value:mime,configurable:true});Object.defineProperty(navigator.mimeTypes,'application/x-shockwave-flash',{value:mime,configurable:true});}}catch(e){}\
try{HTMLEmbedElement.prototype.checkflash=function(){return 1};HTMLObjectElement.prototype.checkflash=function(){return 1};}catch(e){}\
if(window.RufflePlayer)return;window.RufflePlayer=window.RufflePlayer||{};Object.assign(window.RufflePlayer.config,{autoplay:\"on\",unmuteOverlay:\"hidden\",splashScreen:\"hide\"});var s=document.createElement(\"script\");s.src=\"https://lurt-ruffle.localhost/ruffle.js\";(document.head||document.documentElement).appendChild(s);\
}catch(e){}})();"
        .into()
}
