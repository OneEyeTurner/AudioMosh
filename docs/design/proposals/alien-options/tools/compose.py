# Makes the PR's pictures from the stills shots.cjs takes: python3 tools/compose.py <stills dir> media
from PIL import Image, ImageDraw, ImageFont
import os, sys
SRC=sys.argv[1]; M=sys.argv[2]
F=ImageFont.truetype('/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf', 30)
BG=(11,13,18)
def save(im, name, q=82):
    im.save(os.path.join(M,name), 'WEBP', quality=q, method=6); print(name, im.size, os.path.getsize(os.path.join(M,name))//1024, 'KB')
def stack(ims, labels=None, horiz=False, gap=24, bg=BG):
    lh=48 if labels else 0
    if horiz: W=sum(i.width for i in ims)+gap*(len(ims)-1); H=max(i.height for i in ims)+lh
    else: W=max(i.width for i in ims); H=sum(i.height+lh for i in ims)+gap*(len(ims)-1)
    S=Image.new('RGB',(W,H),bg); d=ImageDraw.Draw(S); x=y=0
    for k,i in enumerate(ims):
        if labels: d.text((x+4,y+6),labels[k],fill=(232,234,240),font=F)
        S.paste(i,(x,y+lh))
        if horiz: x+=i.width+gap
        else: y+=i.height+lh+gap
    return S
O=lambda n: Image.open(os.path.join(SRC,n+'.png')).convert('RGB')
for n in ['maker-dark','maker-light','room-dark','room-light','room-16','room-8-light','saucer-maker','wall']: save(O(n),n+'.webp')
save(stack([O('picker-wheel'),O('picker-sliders'),O('picker-chart')],['A  Wheel','B  Sliders (pick)','C  Chart'],horiz=True,gap=40),'pickers.webp')
a=['head','eyes','mouth','top','extra','pattern','hat','glasses','neck','sky']
al=['Head · 14','Eyes · 6 counts, 12 styles','Mouth · 14','On top · 14','Face · 10','Pattern · 8','Hat · 12','Glasses · 9','Neck · 6','Background · 5 styles']
ims=[O('tiles-alien-'+k) for k in a]
save(stack([stack(ims[:5],al[:5]),stack(ims[5:],al[5:])],horiz=True,gap=40),'parts-alien.webp')
s=['hull','dome','rim','lights','trail','trim','decal']; sl=['Hull · 10','Dome · 6','Rim · 6','Lights · 6','Trail · 10','Pattern · 7','Decal · 8']
ims=[O('tiles-saucer-'+k) for k in s]
save(stack([stack(ims[:4],sl[:4]),stack(ims[4:],sl[4:])],horiz=True,gap=40),'parts-saucer.webp')
save(stack([O('slots-confirm'),O('room-quick')],['Saved looks: Replace asks first','In the room: Looks switches in one click'],gap=30),'saved-looks.webp')
save(stack([O('counts'),O('checks')],horiz=True,gap=30),'facts.webp')
