"""Compare article/identity/display evidence without changing documents or user policy.

Use the bundled PDF Python runtime. Source analyses come from idml-render --analysis.
All uncertainty and source addresses survive the comparison; no quality pass is inferred.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import unicodedata

if __package__:
    from .layout_relations import extract_structure
    from .article_graph import identity, intersection, tokens
    from .pdf_evidence import bounded_inspect
    from .workspace_paths import ROOT
    from .article_graph import Budget
else:
    from layout_relations import extract_structure
    from article_graph import identity, intersection, tokens
    from pdf_evidence import bounded_inspect
    from workspace_paths import ROOT
    from article_graph import Budget


def spend(budget,amount=1):
    if not budget.spend(amount):raise ValueError('comparison work budget exceeded')


def read(path):
    path=Path(path)
    if path.stat().st_size>32*1024*1024:raise ValueError('comparison JSON exceeds 32 MiB')
    return json.loads(path.read_text(encoding='utf-8'))


def norm(text):
    return re.sub(r'\s+','',text)


def area(r):
    return max(0,r[2]-r[0])*max(0,r[3]-r[1])


def overlap_ratio(a,b):
    r=intersection(a,b)
    return area(r)/max(1,min(area(a),area(b))) if r else 0


def pdf_identity(pdf):
    nodes=[{'node_id':l['line_id'],'kind':'text','bounds_pt':l['bounds_pt'],'text_excerpt':l['text'],'source_scope':'pdf_page'} for l in pdf['text_lines']]
    result=identity(nodes,pdf)
    result['provenance']={'path':pdf['source_pdf'],'sha256':pdf['sha256'],'document_or_parent_origin':'unavailable in PDF; consult native evidence'}
    return result


def photo_overlaps(pdf):
    visible=[];ignored=[];unmeasured=[]
    budget=Budget()
    for image in pdf['images']:
        r=image['visible_bounds_pt']
        if image['visibility_status']=='unmeasured':unmeasured.append(image['image_id']);continue
        for line in pdf['text_lines']:
            spend(budget)
            if len(visible)+len(ignored)>=10_000:raise ValueError('PDF overlap-record budget exceeded')
            if r and intersection(r,line['bounds_pt']):
                visible.append({'image_id':image['image_id'],'line_id':line['line_id'],'status':'visible_aabb_overlap_candidate'})
            elif intersection(image['drawn_bounds_pt'],line['bounds_pt']):
                ignored.append({'image_id':image['image_id'],'line_id':line['line_id'],'reason':'outside measured visible image; not an overlap finding'})
    return {'visible_overlap_candidates':visible,'drawn_only_overlaps_ignored':ignored,'unmeasured_images':unmeasured,
            'scope':'rectangular-clipped display AABBs; no glyph/alpha collision certification'}


def article_formats(graph,pdf):
    nodes={n['node_id']:n for n in graph['nodes']};result=[]
    budget=Budget()
    for article in graph['articles']:
        roles={};body_lines=[]
        for role in ('heading','subheading'):
            matches=[]
            for part in article['component_geometry'][role]:
                text=norm(nodes[part['node_id']]['text_excerpt'])
                for line in pdf['text_lines']:
                    spend(budget)
                    candidate=norm(line['text'])
                    if candidate and candidate in text and overlap_ratio(part['bounds_pt'],line['bounds_pt'])>.5:
                        matches.append(line)
            roles[role]={'line_ids':sorted({l['line_id'] for l in matches}),
                'font_sizes_pt':sorted({l['font_size_pt'] for l in matches}),
                'normalized_font_names':sorted({l['font_name'] for l in matches}),
                'status':'source-text-and-geometry correspondence candidate' if matches else 'unresolved',
                'component_geometry':article['component_geometry'][role]}
        for line in pdf['text_lines']:
            spend(budget,len(article['body_regions_on_page']))
            r=line['bounds_pt'];center=[(r[0]+r[2])/2,(r[1]+r[3])/2]
            if any(b[0]<=center[0]<=b[2] and b[1]<=center[1]<=b[3] for b in article['body_regions_on_page']):body_lines.append(line)
        counts={}
        for line in body_lines:
            k=(line['font_name'],line['font_size_pt']);counts[k]=counts.get(k,0)+len(line['text'])
        dominant=max(counts,key=counts.get) if counts else None
        result.append({'article_id':article['article_id'],'label_candidate':article['label_candidate'],
            'roles':roles,'body_font_observations':[{'font_name':k[0],'font_size_pt':k[1],'character_weight':v} for k,v in sorted(counts.items())],
            'dominant_body_font':{'font_name':dominant[0],'font_size_pt':dominant[1]} if dominant else None,
            'body_mapping_status':'geometric correspondence candidate; source thread retained separately',
            'importance':'unresolved; font sizes do not rank articles'})
    return result


def assets(folder):
    from PIL import Image
    result=[];total=0
    for path in sorted(Path(folder).rglob('*')):
        if path.is_symlink():raise ValueError('linked asset directory entry not accepted')
        if not path.is_file() or path.suffix.lower() not in {'.jpg','.jpeg','.png','.tif','.tiff','.webp'}:continue
        if len(result)>=1000:raise ValueError('asset count limit exceeded')
        size=path.stat().st_size;total+=size
        if size>64*1024*1024 or total>256*1024*1024:raise ValueError('asset byte budget exceeded')
        with Image.open(path) as image:
            pixels=list(image.size)
        result.append({'path':str(path.resolve()),'name':path.name,'pixels':pixels,'aspect_ratio':pixels[0]/pixels[1],
            'sha256':hashlib.sha256(path.read_bytes()).hexdigest(),'basis':'provided file header; never PDF embedded dimensions'})
    return result


def photo_correspondence(graph,pdf,provided_assets):
    result=[]
    nodes={n['node_id']:n for n in graph['nodes']};budget=Budget()
    def canonical_name(name):return unicodedata.normalize('NFC',re.sub(r'^\d+[-_ ]+','',str(name).replace('\\','/').split('/')[-1]))
    asset_index={}
    for asset in provided_assets:asset_index.setdefault(canonical_name(asset['name']),[]).append(asset)
    for article in graph['articles']:
        for part in article['component_geometry']['photo_or_artwork']:
            n=nodes[part['node_id']];name=(n.get('asset_metadata') or {}).get('asset_name')
            matching_assets=asset_index.get(canonical_name(name),[])
            spend(budget,len(pdf['images']))
            images=sorted(((overlap_ratio(part['bounds_pt'],i['visible_bounds_pt'] or i['drawn_bounds_pt']),i) for i in pdf['images']),key=lambda t:-t[0])
            candidates=[i for score,i in images[:3] if score>.5]
            result.append({'article_id':article['article_id'],'label_candidate':article['label_candidate'],'source_node_id':n['node_id'],
                'source_asset_name':name,'provided_asset_candidates':matching_assets,
                'pdf_image_candidates':candidates,'status':'unresolved' if len(candidates)!=1 or candidates[0]['visibility_status']=='unmeasured' else 'geometry_based_correspondence_candidate',
                'asset_identity':'filename match is a candidate, not proof of pixel equality; original and embedded ratios stay separate',
                'alignment':next((v for v in article['photo_alignment'] if v['photo_node_id']==n['node_id']),None)})
    return result


def compare(reference_report,edited_report,reference_pdf,edited_pdf,reference_page=1,edited_page=1,job=None,provided_assets=None):
    if not 0<reference_page<=len(reference_report['pages']) or not 0<edited_page<=len(edited_report['pages']):raise ValueError('native analysis page indexes are one-based')
    if any(p.get('coordinate_status','supported')!='supported' for p in (reference_pdf,edited_pdf)):raise ValueError('PDF coordinate transform unsupported; geometry comparison unmeasured')
    ref=extract_structure(reference_report,'reference')['article_graph']['pages'][reference_page-1]
    edit=extract_structure(edited_report,'edited')['article_graph']['pages'][edited_page-1]
    ref_formats=article_formats(ref,reference_pdf);edit_formats=article_formats(edit,edited_pdf)
    correspondences=[]
    budget=Budget()
    for article in ref['articles']:
        heading=norm(article['label_candidate']);ranked=[]
        for other in edit['articles']:
            spend(budget)
            text=norm(other['label_candidate']);score=100 if text==heading else len(tokens(article['label_candidate'])&tokens(other['label_candidate']))
            if score:ranked.append((score,other))
        ranked.sort(key=lambda v:-v[0])
        correspondences.append({'reference_article_id':article['article_id'],'reference_label':article['label_candidate'],
            'edited_candidates':[{'article_id':a['article_id'],'label':a['label_candidate'],'evidence':'same normalized title' if score==100 else 'shared title terms'}for score,a in ranked[:3]],
            'status':'strong_text_candidate' if ranked and ranked[0][0]==100 else 'needs_review'})
    ri,ei=pdf_identity(reference_pdf),pdf_identity(edited_pdf)
    changes=[]
    for field in ri['fields']:
        before=sorted({str(c['value']) for c in ri['fields'][field] if c['value'] is not None})
        after=sorted({str(c['value']) for c in ei['fields'][field] if c['value'] is not None})
        if before!=after:
            instructions=[i for i in (job or {}).get('current_instructions',[]) if i.get('field')==field]
            matching=[i for i in instructions if str(i.get('value')) in after]
            changes.append({'field':field,'reference_values':before,'edited_values':after,'explicit_job_instructions':instructions,
                'status':'explicit_job_change' if matching else 'job_instruction_mismatch' if instructions else 'requires_review',
                'template_reference':(job or {}).get('template_reference')})
    ref_sids={e.get('story_id')for e in reference_report['pages'][reference_page-1]['elements']}
    edit_sids={e.get('story_id')for e in edited_report['pages'][edited_page-1]['elements']}
    ref_stories=[s for s in reference_report['stories']if s['story_id']in ref_sids]
    edit_stories=[s for s in edited_report['stories']if s['story_id']in edit_sids]
    technical={'reference_overset_characters':sum(s.get('rendered_overset_characters') or 0 for s in ref_stories),
        'edited_overset_characters':sum(s.get('rendered_overset_characters') or 0 for s in edit_stories),
        'unmeasured_reference_stories':sum(s.get('rendered_overset_characters') is None for s in ref_stories),
        'unmeasured_edited_stories':sum(s.get('rendered_overset_characters') is None for s in edit_stories),
        'scope':'source stories referenced by the selected native page; shared stories remain whole-story measurements',
        'measurement_basis':'idml-render composition with available fonts; not overset certification of the supplied reference PDF',
        'source_report_warnings':{'reference':reference_report.get('warnings',[]),'edited':edited_report.get('warnings',[])},
        'editorial_verdict':'not derived from technical checks'}
    return {'schema_version':1,'reference':{'article_graph':ref,'pdf_evidence':reference_pdf,'format_correspondence':ref_formats,
            'photos':photo_correspondence(ref,reference_pdf,provided_assets or []),'photo_text_overlap':photo_overlaps(reference_pdf),'identity':ri},
        'edited':{'article_graph':edit,'pdf_evidence':edited_pdf,'format_correspondence':edit_formats,
            'photos':photo_correspondence(edit,edited_pdf,provided_assets or []),'photo_text_overlap':photo_overlaps(edited_pdf),'identity':ei},
        'article_correspondence':correspondences,'identity_changes':changes,'current_job':job or {},'technical_checks':technical,
        'editorial_quality':{'verdict':'requires_review','findings':edit['editorial_quality']['findings'],'intent_of_whitespace':'unresolved'},
        'policy_boundary':'user-authored policies, historical observations and explicit job instructions remain separate; no policies are generated or modified'}


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for name in ('reference-analysis','edited-analysis','reference-pdf','edited-pdf','output'):parser.add_argument('--'+name,type=Path,required=True)
    parser.add_argument('--reference-page-index',type=int,default=1,help='one-based native analysis page index')
    parser.add_argument('--edited-page-index',type=int,default=1,help='one-based native analysis page index')
    parser.add_argument('--reference-pdf-page-index',type=int,default=1);parser.add_argument('--edited-pdf-page-index',type=int,default=1)
    parser.add_argument('--job-context',type=Path);parser.add_argument('--assets-dir',type=Path)
    parser.add_argument('--policy',type=Path,default=ROOT/'corpus/editorial-rules.txt');args=parser.parse_args()
    out=args.output.resolve()
    if not out.is_relative_to((ROOT/'tmp').resolve()):parser.error('comparison evidence belongs under repository tmp')
    try:
        out.parent.mkdir(parents=True,exist_ok=True)
        refpdf=bounded_inspect(args.reference_pdf,args.reference_pdf_page_index,work=out.parent/'reference-pdf-worker')
        editpdf=bounded_inspect(args.edited_pdf,args.edited_pdf_page_index,work=out.parent/'edited-pdf-worker')
        original_policy=args.policy.read_bytes() if args.policy.is_file() else b''
        result=compare(read(args.reference_analysis),read(args.edited_analysis),refpdf,editpdf,args.reference_page_index,args.edited_page_index,
            read(args.job_context) if args.job_context else None,assets(args.assets_dir) if args.assets_dir else [])
        result['source_analyses']={k:{'path':str(p.resolve()),'sha256':hashlib.sha256(p.read_bytes()).hexdigest()} for k,p in
            (('reference',args.reference_analysis),('edited',args.edited_analysis))}
        result['user_policy']={'path':str(args.policy.resolve()),'sha256':hashlib.sha256(original_policy).hexdigest(),
            'rules':[l.strip()for l in original_policy.decode('utf-8-sig').splitlines()if l.strip()and not l.lstrip().startswith('#')],
            'status':'user_authored_input; not modified or inferred'}
        if args.policy.is_file() and args.policy.read_bytes()!=original_policy:raise ValueError('user policy changed during comparison')
        payload=json.dumps(result,ensure_ascii=False,indent=2,allow_nan=False)
        if len(payload.encode('utf-8'))>32*1024*1024:raise ValueError('comparison exceeds 32 MiB')
        out.write_text(payload,encoding='utf-8');print(out);return 0
    except (OSError,ValueError,KeyError,TypeError,IndexError,RecursionError) as error:
        parser.exit(1,str(error)[:2048]+'\n')


if __name__=='__main__':raise SystemExit(main())
