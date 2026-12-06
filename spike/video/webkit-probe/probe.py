#!/usr/bin/python3.12
"""Throwaway WebKitGTK probe for the video spike. Not part of the repo.

Usage: probe.py <variant> <outdir>
  variant: tauri   page at tauri://localhost/ (custom scheme registered secure, as wry does)
           https   page loaded with base https://oneeyeturner.github.io/AudioMosh/watch/
           http    page loaded with base http://tauri.localhost/ (the Windows origin)
Reports JSON lines on stdout. The YouTube player is muted; this machine has no sound device.
"""
import base64, json, sys, os
import gi
gi.require_foreign('cairo')
gi.require_version('Gtk', '3.0')
gi.require_version('WebKit2', '4.1')
from gi.repository import Gtk, WebKit2, GLib

variant, outdir = sys.argv[1], sys.argv[2]
here = os.path.dirname(os.path.abspath(__file__))
h264 = base64.b64encode(open(os.path.join(here, 'sample.h264'), 'rb').read()).decode()
ivf = base64.b64encode(open(os.path.join(here, 'sample.ivf'), 'rb').read()).decode()
video_id = os.environ.get('YT_ID', 'M7lc1UVf-VE')  # the IFrame API docs' sample video

PAGE = r"""<!doctype html><html><head><meta charset="utf-8"><title>probe</title></head>
<body style="margin:0;background:#222"><div id="p"></div>
<script>
const R = (k, v) => window.webkit.messageHandlers.report.postMessage(JSON.stringify({k, v}));
function bytes(b64){const s=atob(b64);const u=new Uint8Array(s.length);for(let i=0;i<s.length;i++)u[i]=s.charCodeAt(i);return u;}
function splitAud(u){const idx=[];for(let i=0;i+4<u.length;i++){if(u[i]==0&&u[i+1]==0&&u[i+2]==0&&u[i+3]==1&&(u[i+4]&0x1f)==9)idx.push(i);}
  idx.push(u.length);const out=[];for(let k=0;k+1<idx.length;k++)out.push(u.subarray(idx[k],idx[k+1]));return out;}
function splitIvf(u){const dv=new DataView(u.buffer);let o=32;const out=[];while(o+12<=u.length){const n=dv.getUint32(o,true);out.push(u.subarray(o+12,o+12+n));o+=12+n;}return out;}
async function decodeTest(codec, chunks){
  let n=0, err=null; const t0=performance.now();
  try {
    const dec=new VideoDecoder({output:f=>{n++;f.close();}, error:e=>{err=String(e);}});
    dec.configure({codec, optimizeForLatency:true});
    chunks.forEach((c,i)=>dec.decode(new EncodedVideoChunk({type:i==0?'key':'delta', timestamp:i*33333, data:c})));
    await dec.flush();
  } catch(e) { err = err || String(e); }
  return {codec, frames:n, of:chunks.length, ms:Math.round(performance.now()-t0), err};
}
async function encodeTest(codec){
  let n=0, bytes=0, err=null; const t0=performance.now();
  try {
    const enc=new VideoEncoder({output:c=>{n++;bytes+=c.byteLength;}, error:e=>{err=String(e);}});
    enc.configure({codec, width:1280, height:720, bitrate:2500000, framerate:30, latencyMode:'realtime'});
    const cv=new OffscreenCanvas(1280,720); const g=cv.getContext('2d');
    for(let i=0;i<30;i++){g.fillStyle='hsl('+(i*12)+',60%,50%)';g.fillRect(0,0,1280,720);g.fillStyle='#fff';g.font='48px sans-serif';g.fillText('frame '+i,40+i*10,360);
      const f=new VideoFrame(cv,{timestamp:i*33333}); enc.encode(f,{keyFrame:i==0}); f.close();}
    await enc.flush();
  } catch(e) { err = err || String(e); }
  return {codec, chunks:n, bytes, ms:Math.round(performance.now()-t0), err};
}
async function webcodecs(){
  R('env', {ua:navigator.userAgent, origin:location.origin, href:location.href, secure:window.isSecureContext,
    VideoDecoder:typeof VideoDecoder, VideoEncoder:typeof VideoEncoder, AudioDecoder:typeof AudioDecoder,
    MediaSource:typeof MediaSource, ManagedMediaSource:typeof ManagedMediaSource, RTCPeerConnection:typeof RTCPeerConnection});
  if (typeof VideoDecoder === 'undefined') return;
  const codecs=['avc1.42E01E','avc1.640028','vp8','vp09.00.10.08','av01.0.04M.08','hvc1.1.6.L93.B0'];
  const dsup={}, esup={};
  for (const c of codecs){
    try { dsup[c]=(await VideoDecoder.isConfigSupported({codec:c})).supported; } catch(e){ dsup[c]='err '+e; }
    try { esup[c]=(typeof VideoEncoder==='undefined')?'n/a':(await VideoEncoder.isConfigSupported({codec:c,width:1280,height:720,bitrate:2500000,framerate:30})).supported; } catch(e){ esup[c]='err '+e; }
  }
  R('decoder_supported', dsup); R('encoder_supported', esup);
  R('mse', {h264: typeof MediaSource!=='undefined' && MediaSource.isTypeSupported('video/mp4; codecs="avc1.42E01E"'),
            vp9webm: typeof MediaSource!=='undefined' && MediaSource.isTypeSupported('video/webm; codecs="vp9"')});
  R('decode_h264', await decodeTest('avc1.42E01E', splitAud(bytes('__H264__'))));
  R('decode_vp8', await decodeTest('vp8', splitIvf(bytes('__IVF__'))));
  if (typeof VideoEncoder !== 'undefined') {
    R('encode_h264', await encodeTest('avc1.42E01F'));
    R('encode_vp8', await encodeTest('vp8'));
  }
}
function youtube(){
  window.onYouTubeIframeAPIReady = () => {
    R('yt', 'api ready');
    const p = new YT.Player('p', {width:640, height:360, videoId:'__VID__', playerVars:{playsinline:1, mute:1},
      events:{
        onReady:e=>{R('yt','player ready'); e.target.mute(); e.target.playVideo();
          setTimeout(()=>{ try{ R('yt_rates', p.getAvailablePlaybackRates()); p.setPlaybackRate(1.05);
            setTimeout(()=>R('yt_rate_after_1.05', p.getPlaybackRate()), 1500);}catch(x){R('yt_rates_err',String(x));} }, 8000);
          setTimeout(()=>{ try{ R('yt_time', {t:p.getCurrentTime(), state:p.getPlayerState()}); }catch(x){R('yt_time_err',String(x));} }, 12000);
          setTimeout(()=>{ try{ p.seekTo(30,true); setTimeout(()=>R('yt_after_seek', {t:p.getCurrentTime(), state:p.getPlayerState()}), 3000);}catch(x){} }, 13000);
        },
        onStateChange:e=>R('yt_state', e.data),
        onError:e=>R('yt_error', e.data)}});
  };
  const s=document.createElement('script'); s.src='https://www.youtube.com/iframe_api';
  s.onerror=()=>R('yt','iframe_api script failed to load'); document.head.appendChild(s);
}
webcodecs().catch(e=>R('webcodecs_err', String(e))).finally(youtube);
</script></body></html>
""".replace('__H264__', h264).replace('__IVF__', ivf).replace('__VID__', video_id)

out = []
def report(_mgr, value):
    try:
        s = value.to_json(0) if hasattr(value, 'to_json') else value.get_js_value().to_json(0)
        rec = json.loads(json.loads(s))
    except Exception as e:  # noqa
        rec = {'k': 'decode_report_error', 'v': str(e)}
    rec['variant'] = variant
    print(json.dumps(rec), flush=True)

ctx = WebKit2.WebContext.get_default()
mgr = WebKit2.UserContentManager()
mgr.connect('script-message-received::report', report)
mgr.register_script_message_handler('report')

def scheme(req):
    data = PAGE.encode()
    stream = Gio.MemoryInputStream.new_from_data(data)
    req.finish(stream, len(data), 'text/html')

from gi.repository import Gio
if variant == 'tauri':
    ctx.get_security_manager().register_uri_scheme_as_secure('tauri')
    ctx.register_uri_scheme('tauri', scheme)

view = WebKit2.WebView.new_with_user_content_manager(mgr)
s = view.get_settings()
s.set_enable_webgl(True); s.set_enable_webaudio(True)
# What features does this WebKitGTK ship, and which are on by default? (wry toggles none of them.)
try:
    feats = WebKit2.Settings.get_all_features()
    rows = []
    for i in range(feats.get_length()):
        f = feats.get(i)
        ident = f.get_identifier()
        if any(w in ident.lower() for w in ('codec', 'mediasource', 'mediastream', 'webrtc', 'peerconnection')):
            rows.append({'id': ident, 'default': f.get_default_value(), 'status': f.get_status().value_nick, 'now': s.get_feature_enabled(f)})
    print(json.dumps({'k': 'features', 'v': rows, 'variant': variant}), flush=True)
except Exception as e:  # noqa
    print(json.dumps({'k': 'features_err', 'v': str(e), 'variant': variant}), flush=True)

win = Gtk.Window(); win.set_default_size(800, 500); win.add(view); win.show_all()
if variant == 'tauri':
    view.load_uri('tauri://localhost/index.html')
elif variant == 'https':
    view.load_html(PAGE, os.environ.get('BASE', 'https://oneeyeturner.github.io/AudioMosh/watch/'))
else:
    view.load_html(PAGE, 'http://tauri.localhost/')

def snap():
    def done(v, res):
        try:
            surf = v.get_snapshot_finish(res)
            surf.write_to_png(os.path.join(outdir, f'snap-{variant}.png'))
        except Exception as e:  # noqa
            print(json.dumps({'k': 'snap_err', 'v': str(e), 'variant': variant}), flush=True)
        Gtk.main_quit()
    view.get_snapshot(WebKit2.SnapshotRegion.VISIBLE, WebKit2.SnapshotOptions.NONE, None, done)
    return False

GLib.timeout_add_seconds(int(os.environ.get('PROBE_SECS', '25')), snap)
GLib.timeout_add_seconds(60, lambda: (Gtk.main_quit(), False)[1])
Gtk.main()
