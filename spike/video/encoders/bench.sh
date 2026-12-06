#!/usr/bin/env bash
# Throwaway encoder benchmark for the video spike. Not part of the repo.
# Sources: 300 frames each, treated as 30 fps (10 s). Raw yuv420p input, so decode costs nothing.
set -euo pipefail
# Needs text.txt beside it: fold -w 110 -s ../../../ARCHITECTURE.md | head -3000 > text.txt
cd "$(dirname "$0")"
FONT=/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf
CLIP=sintel_trailer-1080p.mp4  # https://download.blender.org/durian/trailer/sintel_trailer-1080p.mp4 (CC BY 3.0)
N=300
out=results.csv
echo "source,res,encoder,settings,threads,wall_s,user_s,enc_fps,kbps,psnr_y" > "$out"

make_src() { # name res
  local name=$1 res=$2 w h; w=${res%x*}; h=${res#*x}
  local f="src_${name}_${h}.yuv"
  [ -f "$f" ] && return
  case $name in
    pattern) ffmpeg -v error -f lavfi -i "testsrc2=size=${res}:rate=30" -frames:v $N -pix_fmt yuv420p -f rawvideo "$f" ;;
    screen)  # a document scrolling at 120 px/s over a white page with a static sidebar
      ffmpeg -v error -f lavfi -i "color=c=white:size=${res}:rate=30" -frames:v $N \
        -vf "drawbox=x=0:y=0:w=iw*0.18:h=ih:color=0x2b2d31:t=fill,drawtext=fontfile=${FONT}:textfile=text.txt:fontsize=$((h/45)):fontcolor=black:x=w*0.2:y=h*0.05-t*120:line_spacing=6:expansion=none" \
        -pix_fmt yuv420p -f rawvideo "$f" ;;
    movie)   # Sintel trailer from 0:10, 300 source frames retimed to 30 fps
      ffmpeg -v error -ss 10 -i "$CLIP" -frames:v $N -vf "scale=${w}:${h}:flags=bicubic" -pix_fmt yuv420p -f rawvideo "$f" ;;
  esac
}

run() { # source res encoder settings threads ffmpeg-args...
  local src=$1 res=$2 enc=$3 settings=$4 threads=$5; shift 5
  local h=${res#*x} f="src_${src}_${res#*x}.yuv" o="out.mkv"
  local t0 t1 user
  TIMEFORMAT='%R %U'
  { time ffmpeg -v error -y -f rawvideo -pix_fmt yuv420p -s "$res" -r 30 -i "$f" "$@" "$o" 2>ffmpeg.err ; } 2> time.txt
  read -r wall user < time.txt
  local bytes; bytes=$(ffprobe -v error -select_streams v:0 -show_entries format=size -of default=nw=1:nk=1 "$o")
  local kbps; kbps=$(python3 -c "print(round($bytes*8/10/1000))")
  local fps; fps=$(python3 -c "print(round($N/$wall,1))")
  local psnr; psnr=$(ffmpeg -v info -i "$o" -f rawvideo -pix_fmt yuv420p -s "$res" -r 30 -i "$f" -lavfi "[0:v]settb=1/30,setpts=N[a];[1:v]settb=1/30,setpts=N[b];[a][b]psnr" -f null - 2>&1 | grep -o 'y:[0-9.]*' | head -1 | cut -d: -f2)
  echo "$src,$res,$enc,$settings,$threads,$wall,$user,$fps,$kbps,$psnr" | tee -a "$out"
}

for src in pattern screen movie; do
  for res in 1280x720 1920x1080; do
    make_src $src $res
    h=${res#*x}; tgt=$([ "$h" = 720 ] && echo 2500k || echo 4500k)
    run $src $res x264 "ultrafast zerolatency crf23" 1 -c:v libx264 -preset ultrafast -tune zerolatency -crf 23 -threads 1
    run $src $res x264 "veryfast zerolatency crf23" 1 -c:v libx264 -preset veryfast -tune zerolatency -crf 23 -threads 1
    run $src $res x264 "veryfast zerolatency cbr $tgt" 4 -c:v libx264 -preset veryfast -tune zerolatency -b:v $tgt -maxrate $tgt -bufsize $tgt -g 60 -threads 4
    run $src $res svt-av1 "preset12 crf35" 1 -c:v libsvtav1 -preset 12 -crf 35 -svtav1-params lp=1:tune=0 -g 60
    run $src $res svt-av1 "preset10 crf35" 4 -c:v libsvtav1 -preset 10 -crf 35 -svtav1-params lp=4:tune=0 -g 60
    run $src $res vp8 "realtime cpu8 $tgt" 1 -c:v libvpx -deadline realtime -cpu-used 8 -b:v $tgt -g 60 -threads 1
  done
  rm -f src_${src}_*.yuv
done
rm -f out.mkv time.txt
