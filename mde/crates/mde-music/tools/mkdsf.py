# Writes a 1 second DSD64 stereo DSF file of a 1 kHz tone (amplitude 0.5, first-order sigma-delta) for testing the DSD path.
# Usage: python3 mkdsf.py out.dsf   (no DSD encoder is needed; check with:
#   gst-launch-1.0 filesrc location=out.dsf ! decodebin ! audioconvert ! level ! fakesink  -> rms about -9.03 dB)
import struct, math, sys
rate=2822400; secs=1; n=rate*secs; blk=4096; ch=2
# first-order sigma-delta of a 1 kHz sine at amplitude 0.5
bits=[]; integ=0.0; y=-1.0
for i in range(n):
    x=0.5*math.sin(2*math.pi*1000*i/rate)
    integ+=x-y
    y=1.0 if integ>=0 else -1.0
    bits.append(1 if y>0 else 0)
# pack LSB first into bytes
by=bytearray()
for i in range(0,n,8):
    b=0
    for k in range(8):
        b|=bits[i+k]<<k
    by.append(b)
per=len(by)
# pad to whole blocks
pad=(-per)%blk
by+=bytes(pad)
nblocks=len(by)//blk
chdata=[bytes(by) for _ in range(ch)]  # same tone in both channels
data=b''
for b in range(nblocks):
    for c in range(ch):
        data+=chdata[c][b*blk:(b+1)*blk]
fmt=struct.pack('<4sQIIIIIIQI4s'.replace('4sQ','4sQ'),b'fmt ',52,1,0,2,ch,rate,1,n,blk,b'\0\0\0\0')
dchunk=b'data'+struct.pack('<Q',12+len(data))+data
total=28+len(fmt)+len(dchunk)
head=b'DSD '+struct.pack('<QQQ',28,total,0)
open(sys.argv[1],'wb').write(head+fmt+dchunk)
print(total)
