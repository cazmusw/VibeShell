"""Synthetic PE unit-test scaffolding. Never execute these byte fixtures."""
import struct
def pe(machine=0x8664,subsystem=2,section=b'.text',payload=b'',overlay=b'',flags=0x22,clr=False):
    is64=machine in (0x8664,0xaa64); optlen=240 if is64 else 224
    image=bytearray(1024)
    image[0:2]=b'MZ';struct.pack_into('<I',image,60,128)
    struct.pack_into('<4sHHIIIHH',image,128,b'PE\x00\x00',machine,1,1,0,0,optlen,flags)
    opt=152;struct.pack_into('<H',image,opt,0x20b if is64 else 0x10b)
    struct.pack_into('<I',image,opt+16,4096);struct.pack_into('<II',image,opt+32,4096,512)
    struct.pack_into('<II',image,opt+56,8192,512)
    struct.pack_into('<H',image,opt+68,subsystem)
    dd=112 if is64 else 96;struct.pack_into('<I',image,opt+dd-4,16)
    if clr:struct.pack_into('<II',image,opt+dd+14*8,4096+128,72);struct.pack_into('<IHH',image,512+128,72,2,5)
    sec=opt+optlen;struct.pack_into('<8sIIIIIIHHI',image,sec,section,512,4096,512,512,0,0,0,0,0x60000020)
    image[512:512+len(payload)]=payload
    return bytes(image)+overlay
