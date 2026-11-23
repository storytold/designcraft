"""Optional PDF evidence adapter. CLI parsing runs in a memory/time bounded worker.

Requires the bundled PDF runtime (pypdf 6.21+ and pdfplumber). It never writes a PDF.
Only rectangular clipping is certified. Unsupported paths/masks leave visibility
unmeasured rather than treating the transformed image rectangle as visible ink.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import uuid

ROOT = Path(__file__).resolve().parents[1]
MAX_FILE = 64 * 1024 * 1024
MAX_STREAM = 8 * 1024 * 1024
MAX_OPS = 200_000
MAX_OBJECTS = 10_000
MAX_OUTPUT = 32 * 1024 * 1024
MEMORY = 1024 * 1024 * 1024


def normal_font(name):
    return re.sub(r"^[A-Z]{6}\+", "", name)


def matrix(values):
    if len(values) != 6:
        raise ValueError("invalid PDF matrix")
    result = tuple(float(v) for v in values)
    if any(not math.isfinite(v) or abs(v) > 1e9 for v in result):
        raise ValueError("nonfinite/excessive PDF transform")
    return result


def multiply(a, b):
    x,y,z,w,u,v = a; A,B,C,D,E,F = b
    return matrix((x*A+z*B,y*A+w*B,x*C+z*D,y*C+w*D,x*E+z*F+u,y*E+w*F+v))


def point(m, x, y):
    a,b,c,d,e,f = m
    p=(a*x+c*y+e,b*x+d*y+f)
    if any(not math.isfinite(v) or abs(v)>1e9 for v in p):
        raise ValueError("excessive PDF geometry")
    return p


def box(points):
    return [min(p[0] for p in points),min(p[1] for p in points),max(p[0] for p in points),max(p[1] for p in points)] if points else None


def intersect(a,b):
    r=[max(a[0],b[0]),max(a[1],b[1]),min(a[2],b[2]),min(a[3],b[3])]
    return r if r[2]>r[0] and r[3]>r[1] else None


def clip_polygon(points, rect):
    for axis,limit,less in ((0,rect[0],False),(0,rect[2],True),(1,rect[1],False),(1,rect[3],True)):
        output=[]
        if not points:break
        previous=points[-1]
        inside=lambda p: p[axis]<=limit if less else p[axis]>=limit
        for current in points:
            if inside(current)!=inside(previous):
                fraction=(limit-previous[axis])/(current[axis]-previous[axis])
                output.append(tuple(previous[i]+fraction*(current[i]-previous[i]) for i in (0,1)))
            if inside(current):output.append(current)
            previous=current
        points=output
    area=abs(sum(a[0]*b[1]-a[1]*b[0] for a,b in zip(points,points[1:]+points[:1])))/2 if points else 0
    return points if area>1e-8 else []


def rectangular(points):
    if len(points)==5 and points[0]==points[-1]:points=points[:-1]
    return len(points)==4 and len(set(points))==4 and all(abs(a[0]-b[0])<1e-7 or abs(a[1]-b[1])<1e-7 for a,b in zip(points,points[1:]+points[:1]))


class Scanner:
    def __init__(self,reader,page):
        self.reader=reader;self.page=page;self.images=[];self.rules=[];self.ops=0;self.bytes=0;self.warnings=[]
        self.crop=[float(v) for v in page.cropbox]
        self.supported=int(page.get('/Rotate',0))%360==0 and float(page.get('/UserUnit',1))==1

    def local(self,p):
        return [p[0]-self.crop[0],self.crop[3]-p[1]]

    def local_box(self,r):
        return box([self.local((r[0],r[1])),self.local((r[2],r[3]))]) if r else None

    def walk(self,stream,resources,ctm=(1,0,0,1,0,0),clip=None,known=True,depth=0,active=()):
        from pypdf.generic import ContentStream
        if depth>16:raise ValueError('PDF Form nesting limit exceeded')
        resources=resources.get_object() if hasattr(resources,'get_object') else resources
        data=stream.get_data() if hasattr(stream,'get_data') else ContentStream(stream,self.reader).get_data()
        self.bytes+=len(data)
        if len(data)>MAX_STREAM or self.bytes>MAX_OUTPUT:raise ValueError('PDF decoded-content budget exceeded')
        content=ContentStream(stream,self.reader)
        clip=self.crop if clip is None else clip
        stack=[];paths=[];current=[];pending_clip=False;path_supported=True;line_width=1.0

        def finish_path():
            nonlocal clip,known,paths,current,pending_clip,path_supported
            if current:paths.append(current)
            if pending_clip:
                if path_supported and len(paths)==1 and rectangular(paths[0]):
                    clip=intersect(clip,box(paths[0])) if clip else None
                elif not paths:
                    clip=None
                else:
                    known=False
            paths=[];current=[];pending_clip=False;path_supported=True

        for operands,operator in content.operations:
            self.ops+=1
            if self.ops>MAX_OPS:raise ValueError('PDF operator budget exceeded')
            if operator==b'q':
                if len(stack)>=64:raise ValueError('PDF graphics-state nesting limit exceeded')
                stack.append((ctm,clip,known,line_width))
            elif operator==b'Q':
                if not stack:raise ValueError('unbalanced PDF graphics state')
                ctm,clip,known,line_width=stack.pop()
            elif operator==b'cm':ctm=multiply(ctm,matrix(operands))
            elif operator==b'w':
                line_width=float(operands[0])
                if not math.isfinite(line_width) or not 0<=line_width<=1e6:raise ValueError('invalid PDF stroke width')
            elif operator==b're':
                x,y,w,h=map(float,operands)
                if current:paths.append(current);current=[]
                paths.append([point(ctm,X,Y) for X,Y in ((x,y),(x+w,y),(x+w,y+h),(x,y+h))])
            elif operator==b'm':
                if current:paths.append(current)
                current=[point(ctm,*map(float,operands))]
            elif operator==b'l':current.append(point(ctm,*map(float,operands)))
            elif operator==b'h':
                if current and current[-1]!=current[0]:current.append(current[0])
            elif operator in (b'c',b'v',b'y'):
                path_supported=False
            elif operator in (b'W',b'W*'):pending_clip=True
            elif operator in (b'S',b's',b'f',b'F',b'f*',b'B',b'B*',b'b',b'b*',b'n'):
                if operator in (b'S',b's',b'B',b'B*',b'b',b'b*') and path_supported:
                    for p in paths+([current] if current else []):
                        if len(p)==2:
                            start,end=map(self.local,p)
                            if min(abs(end[0]-start[0]),abs(end[1]-start[1]))<.05 and max(abs(end[0]-start[0]),abs(end[1]-start[1]))>=12:
                                if len(self.rules)>=MAX_OBJECTS:raise ValueError('PDF rule budget exceeded')
                                self.rules.append({'centerline_pt':[start,end],'orientation':'horizontal' if abs(end[0]-start[0])>=12 else 'vertical',
                                    'length_pt':math.dist(start,end),'source_scope':'pdf_form' if depth else 'pdf_page','role':'unresolved',
                                    'stroke_width_source_units':line_width,'clipping_status':'unmeasured' if not known else 'rectangular_clip_known',
                                    'document_or_parent_origin':'unavailable_in_pdf'})
                if operator in (b'f',b'F',b'f*',b'B',b'B*',b'b',b'b*') and path_supported:
                    for p in paths+([current] if current else []):
                        if not rectangular(p):continue
                        r=box([self.local(v) for v in p]);width,height=r[2]-r[0],r[3]-r[1]
                        if 0<min(width,height)<=3 and max(width,height)>=12 and max(width,height)>=min(width,height)*10:
                            if len(self.rules)>=MAX_OBJECTS:raise ValueError('PDF rule budget exceeded')
                            horizontal=width>=height
                            self.rules.append({'centerline_pt':[[r[0],(r[1]+r[3])/2],[r[2],(r[1]+r[3])/2]] if horizontal else [[(r[0]+r[2])/2,r[1]],[(r[0]+r[2])/2,r[3]]],
                                'orientation':'horizontal' if horizontal else 'vertical','length_pt':max(width,height),'source_scope':'pdf_form' if depth else 'pdf_page',
                                'source_kind':'thin_filled_rectangle','role':'unresolved','clipping_status':'unmeasured' if not known else 'rectangular_clip_known',
                                'document_or_parent_origin':'unavailable_in_pdf'})
                finish_path()
            elif operator==b'gs':
                states=resources.get('/ExtGState')or{}
                states=states.get_object() if hasattr(states,'get_object') else states
                gs=states.get(operands[0])
                if gs:
                    gs=gs.get_object()
                    if gs.get('/SMask') not in (None,'/None') or float(gs.get('/ca',1))!=1:known=False
            elif operator==b'Tr':
                if int(operands[0])>=4:known=False
            elif operator==b'Do':
                xobjects=resources.get('/XObject') or {}
                xobjects=xobjects.get_object() if hasattr(xobjects,'get_object') else xobjects
                ref=xobjects.get(operands[0])
                if ref is None:raise ValueError('missing PDF XObject')
                obj=ref.get_object();key=(getattr(ref,'idnum',None),getattr(ref,'generation',None),str(operands[0]))
                if key in active:raise ValueError('cyclic PDF Form reference')
                if obj.get('/Subtype')=='/Form':
                    xf=multiply(ctm,matrix(obj.get('/Matrix',(1,0,0,1,0,0))))
                    bounds=list(map(float,obj.get('/BBox',self.crop)))
                    quad=[point(xf,x,y) for x,y in ((bounds[0],bounds[1]),(bounds[2],bounds[1]),(bounds[2],bounds[3]),(bounds[0],bounds[3]))]
                    form_clip=intersect(clip,box(quad)) if clip else None
                    # A zero-area clip stays empty; use an empty rectangle rather than the page default.
                    self.walk(obj,obj.get('/Resources',resources),xf,form_clip or [0,0,0,0],known and rectangular(quad),depth+1,active+(key,))
                elif obj.get('/Subtype')=='/Image':
                    if len(self.images)>=MAX_OBJECTS:raise ValueError('PDF image budget exceeded')
                    pixels=[int(obj.get('/Width',0)),int(obj.get('/Height',0))]
                    if any(not 0<v<=1_000_000 for v in pixels):raise ValueError('invalid PDF image dimensions')
                    quad=[point(ctm,x,y) for x,y in ((0,0),(1,0),(1,1),(0,1))]
                    measurable=known and self.supported and obj.get('/SMask') is None and obj.get('/Mask') is None and not obj.get('/ImageMask',False)
                    visible=clip_polygon(quad,clip) if measurable and clip else []
                    self.images.append({'image_id':f'pdf-image-{len(self.images)+1}','object_id':getattr(ref,'idnum',None),'name':str(operands[0]),
                        'pdf_embedded_pixels':pixels,'pdf_embedded_aspect_ratio':pixels[0]/pixels[1],
                        'source_asset_pixels':None,'source_asset_relation':'unresolved; embedded pixels do not identify the original linked asset',
                        'drawn_polygon_pt':[self.local(p) for p in quad],'drawn_bounds_pt':self.local_box(box(quad)),
                        'visible_polygon_pt':[self.local(p) for p in visible] if measurable else None,
                        'visible_bounds_pt':box([self.local(p) for p in visible]) if measurable else None,
                        'visibility_status':('measured_rectangular_clipping' if visible else 'clipped_out') if measurable else 'unmeasured',
                        'visibility_reason':None if measurable else 'unsupported clip path, mask, rotation or user unit',
                        'clip_bounds_pt':self.local_box(clip) if known else None,'source_scope':'pdf_form' if depth else 'pdf_page',
                        'coordinate_system':'crop-page-local points, y down','graphic_to_page_transform_pdf':list(ctm)})
            elif operator==b'INLINE IMAGE':
                self.warnings.append('inline image visibility unmeasured')


def inspect_pdf(path,page_index=1):
    """Worker entry point. Tests may call this on small synthetic PDFs only."""
    import pdfplumber
    from pypdf import PdfReader
    from pypdf._configuration import overwrite_configuration
    overwrite_configuration(maximum_declared_stream_length=MAX_FILE,array_based_stream_maximum_output_length=MAX_STREAM,
        zlib_maximum_output_length=MAX_STREAM,lzw_maximum_output_length=MAX_STREAM,run_length_maximum_output_length=MAX_STREAM,
        array_maximum_element_count=200_000,dictionary_maximum_element_count=MAX_OBJECTS)
    path=Path(path).resolve(strict=True)
    if path.stat().st_size>MAX_FILE:raise ValueError('PDF exceeds 64 MiB')
    source_hash=hashlib.sha256(path.read_bytes()).hexdigest()
    reader=PdfReader(path,strict=True)
    if not 0<page_index<=min(1000,len(reader.pages)):raise ValueError('PDF page index out of range')
    page=reader.pages[page_index-1];scanner=Scanner(reader,page)
    if page.get_contents() is not None:scanner.walk(page.get_contents(),page.get('/Resources') or {})
    with pdfplumber.open(path) as pdf:
        p=pdf.pages[page_index-1];chars=p.chars
        if len(chars)>100_000:raise ValueError('PDF character budget exceeded')
        groups={}
        for char in chars:
            if not char['text'].strip():continue
            name=normal_font(char['fontname']);key=(round(char['top']*2)/2,round(char['size'],3),name)
            groups.setdefault(key,[]).append(char)
        lines=[]
        for (_,size,name),group in sorted(groups.items()):
            segments=[];current=[]
            for char in sorted(group,key=lambda c:c['x0']):
                if current and char['x0']-current[-1]['x1']>max(8,size*.65):segments.append(current);current=[]
                current.append(char)
            if current:segments.append(current)
            for segment in segments:
                lines.append({'line_id':f'pdf-line-{len(lines)+1}','text':''.join(c['text'] for c in segment)[:1024],
                    'bounds_pt':[min(c['x0'] for c in segment),min(c['top'] for c in segment),max(c['x1'] for c in segment),max(c['bottom'] for c in segment)],
                    'font_size_pt':size,'font_name':name,'raw_font_names':sorted({c['fontname'] for c in segment}),
                    'role':'unresolved','reading_order':'unresolved; geometric line grouping, never PDF object order'})
        if len(lines)>MAX_OBJECTS:raise ValueError('PDF text-line budget exceeded')
    if hashlib.sha256(path.read_bytes()).hexdigest()!=source_hash:raise ValueError('PDF changed during inspection')
    return {'schema_version':1,'source_pdf':str(path),'sha256':source_hash,
        'document_page_index':page_index,'width_pt':scanner.crop[2]-scanner.crop[0],'height_pt':scanner.crop[3]-scanner.crop[1],
        'images':scanner.images,'separators':scanner.rules,'text_lines':lines,'warnings':scanner.warnings,
        'limits':{'operators':scanner.ops,'decoded_content_bytes':scanner.bytes,'worker_memory_bytes':MEMORY},
        'semantics':'PDF display evidence only; subset prefixes normalized, no story/thread/article ownership inferred',
        'coordinate_status':'supported' if scanner.supported else 'unmeasured_rotation_or_user_unit'}


def windows_job(process):
    import ctypes
    from ctypes import wintypes as w
    class Basic(ctypes.Structure):
        _fields_=[('per_process',ctypes.c_int64),('per_job',ctypes.c_int64),('flags',w.DWORD),('minimum',ctypes.c_size_t),('maximum',ctypes.c_size_t),
                  ('active',w.DWORD),('affinity',ctypes.c_size_t),('priority',w.DWORD),('scheduling',w.DWORD)]
    class IO(ctypes.Structure):
        _fields_=[(n,ctypes.c_uint64) for n in ('ro','wo','oo','rb','wb','ob')]
    class Extended(ctypes.Structure):
        _fields_=[('basic',Basic),('io',IO),('process_memory',ctypes.c_size_t),('job_memory',ctypes.c_size_t),('peak_process',ctypes.c_size_t),('peak_job',ctypes.c_size_t)]
    k=ctypes.WinDLL('kernel32',use_last_error=True)
    k.CreateJobObjectW.argtypes=[ctypes.c_void_p,w.LPCWSTR];k.CreateJobObjectW.restype=w.HANDLE
    k.SetInformationJobObject.argtypes=[w.HANDLE,ctypes.c_int,ctypes.c_void_p,w.DWORD];k.SetInformationJobObject.restype=w.BOOL
    k.AssignProcessToJobObject.argtypes=[w.HANDLE,w.HANDLE];k.AssignProcessToJobObject.restype=w.BOOL
    k.CloseHandle.argtypes=[w.HANDLE];k.CloseHandle.restype=w.BOOL
    handle=k.CreateJobObjectW(None,None)
    if not handle:raise OSError('cannot create PDF worker memory limit')
    limits=Extended();limits.basic.flags=0x2000|0x100;limits.process_memory=MEMORY
    if not k.SetInformationJobObject(handle,9,ctypes.byref(limits),ctypes.sizeof(limits)) or not k.AssignProcessToJobObject(handle,w.HANDLE(int(process._handle))):
        k.CloseHandle(handle);raise OSError('cannot constrain PDF worker; parsing was not started')
    return lambda:k.CloseHandle(handle)


def bounded_inspect(path,page_index=1,work=None,timeout=90):
    work=Path(work or ROOT/'tmp/pdf-evidence');work.mkdir(parents=True,exist_ok=True)
    if not work.resolve().is_relative_to((ROOT/'tmp').resolve()):raise ValueError('PDF working files must stay in repository tmp')
    with tempfile.TemporaryDirectory(dir=work) as folder:
        output=Path(folder)/'evidence.json';log=work/f'worker-{uuid.uuid4().hex[:12]}.log'
        with log.open('wb') as stream:
            child=subprocess.Popen([sys.executable,'-X',f'pycache_prefix={ROOT / "tmp/pycache"}',str(Path(__file__).resolve()),'--worker',str(Path(path).resolve()),str(page_index),str(output)],
                stdin=subprocess.PIPE,stdout=subprocess.DEVNULL,stderr=stream)
            close=lambda:None
            try:
                if os.name=='nt':close=windows_job(child)
                if child.stdin is None:raise ValueError('PDF worker handshake unavailable')
                child.stdin.write(b'go\n');child.stdin.close()
                deadline=time.monotonic()+timeout
                while child.poll() is None:
                    if time.monotonic()>deadline or log.stat().st_size>MAX_STREAM:raise ValueError(f'PDF worker time/log budget exceeded; see {log}')
                    time.sleep(.1)
                if child.returncode!=0:raise ValueError(f'PDF worker failed ({child.returncode}); see {log}')
                if output.stat().st_size>MAX_OUTPUT:raise ValueError('PDF evidence exceeds 32 MiB')
                result=json.loads(output.read_text(encoding='utf-8'));result['worker_log']=str(log);return result
            finally:
                if child.poll() is None:child.kill();child.wait()
                close()


def main():
    if len(sys.argv)>1 and sys.argv[1]=='--worker':
        if os.name!='nt':
            import resource
            resource.setrlimit(resource.RLIMIT_AS,(MEMORY,MEMORY))
        if sys.stdin.buffer.readline(8)!=b'go\n':return 1
        result=inspect_pdf(sys.argv[2],int(sys.argv[3]));payload=json.dumps(result,ensure_ascii=False,allow_nan=False)
        if len(payload.encode('utf-8'))>MAX_OUTPUT:raise ValueError('PDF evidence output limit exceeded')
        Path(sys.argv[4]).write_text(payload,encoding='utf-8');return 0
    parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--in',dest='source',type=Path,required=True)
    parser.add_argument('--page-index',type=int,default=1);parser.add_argument('--output',type=Path,required=True);args=parser.parse_args()
    if not args.output.resolve().is_relative_to((ROOT/'tmp').resolve()):parser.error('output must be under repository tmp')
    try:
        result=bounded_inspect(args.source,args.page_index,args.output.parent)
        args.output.write_text(json.dumps(result,ensure_ascii=False,indent=2),encoding='utf-8');print(args.output);return 0
    except (OSError,ValueError,KeyError,RecursionError,TypeError) as error:
        print(str(error)[:2048],file=sys.stderr);return 1


if __name__=='__main__':
    raise SystemExit(main())
