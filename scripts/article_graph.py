"""Bounded article/flow observations, deliberately separate from user policy.

Source threads are facts about a story, not proof that every story is one article.
Cross-story ownership remains a reviewable candidate, even with strong signals.
"""
from __future__ import annotations

from collections import Counter
import math
import re

if __package__:
    from .separator_spacing import rectangle
else:
    from separator_spacing import rectangle

MAX_WORK = 1_000_000
MAX_RELATIONS = 10_000
MAX_NODES = 50_000
MAX_LIBRARY_GRAPH_RECORDS = 100_000
ROLE_WORDS = {
    "byline": ("기자명", "byline"),
    "caption": ("사진설명", "사진 설명", "캡션", "caption"),
    "subheading": ("부제", "subtitle", "subhead"),
    "heading": ("제목", "headline", "heading", "title"),
    "body": ("본문", "body"),
}
STOP = {"학생들이", "학생들은", "전교생이", "사진제공", "이번", "지난", "있다", "했다", "교육", "기자"}


class Budget:
    def __init__(self):
        self.work = 0
        self.truncated = False
        self.relations = 0
        self.formats = 0
        self.nodes = 0

    def spend(self, amount=1):
        self.work += amount
        if self.work > MAX_WORK:
            self.truncated = True
            return False
        return True


def span_role(span):
    names = (span.get("paragraph_style", "") + " " + span.get("character_style", "")).casefold()
    return next((r for r, words in ROLE_WORDS.items() if any(w in names for w in words)), "unresolved")


def union(boxes):
    return [min(b[0] for b in boxes), min(b[1] for b in boxes), max(b[2] for b in boxes), max(b[3] for b in boxes)] if boxes else None


def intersection(a, b):
    r = [max(a[0], b[0]), max(a[1], b[1]), min(a[2], b[2]), min(a[3], b[3])]
    return r if r[2] > r[0] and r[3] > r[1] else None


def subtract_rect(region, occupied):
    overlap=intersection(region,occupied)
    if overlap is None:return [region]
    x0,y0,x1,y1=region;u0,v0,u1,v1=overlap
    return [r for r in ([x0,y0,x1,v0],[x0,v1,x1,y1],[x0,v0,u0,v1],[u1,v0,x1,v1]) if r[2]>r[0] and r[3]>r[1]]


def tokens(text):
    return set(re.findall(r"[가-힣A-Za-z0-9]{3,}", text[:1024])) - STOP


def confidence(level, basis):
    return {"level": level, "basis": basis, "calibrated_probability": False}


def image_display(element):
    native = element.get("graphic_display")
    if native is not None:
        if not isinstance(native,dict):raise ValueError('invalid graphic display evidence')
        for key in ('frame_bounds_pt','drawn_bounds_pt','visible_bounds_pt'):
            if native.get(key) is not None:rectangle(native[key])
        for key in ('drawn_polygon_pt','visible_polygon_pt'):
            if native.get(key) is not None:
                if not isinstance(native[key],list) or len(native[key])>32:raise ValueError('graphic polygon budget exceeded')
                for p in native[key]:
                    if not isinstance(p,list) or len(p)!=2:raise ValueError('invalid graphic polygon point')
                    rectangle([p[0],p[1],p[0],p[1]])
        for key in ('source_asset_pixels','pdf_embedded_pixels'):
            if native.get(key) is not None and (not isinstance(native[key],list) or len(native[key])!=2 or
                any(isinstance(v,bool) or not isinstance(v,int) or not 0<v<=2**32-1 for v in native[key])):raise ValueError('invalid graphic pixel dimensions')
        return native
    return {"frame_bounds_pt": element["bounds_pt"], "drawn_bounds_pt": None, "visible_bounds_pt": None,
            "status": "unmeasured", "reason": "legacy report has no frame/asset clipping measurement",
            "source_asset_pixels": None, "pdf_embedded_pixels": None}


def identity(nodes, page):
    fields = {k: [] for k in ("printed_page_number", "section_name", "issue_number", "publication_date", "publisher")}
    for node in nodes:
        if node["kind"] != "text" or node["bounds_pt"][1] > page["height_pt"] * .09:
            continue
        text = node["text_excerpt"].strip()
        evidence = {"node_id": node["node_id"], "source_scope": node["source_scope"], "raw_text": text}
        issue = re.search(r"(?:제\s*)?(\d{2,6})\s*호", text)
        date = re.search(r"(\d{4})년\s*(\d{1,2})월\s*(\d{1,2})일", text)
        if issue:
            fields["issue_number"].append({"value": int(issue[1]), "status": "observed_text", **evidence})
        if date:
            fields["publication_date"].append({"value": "-".join((date[1], date[2].zfill(2), date[3].zfill(2))), "status": "observed_text", **evidence})
        if text.isascii() and text.isdigit() and 0 < len(text) <= 4:
            fields["printed_page_number"].append({"value": int(text), "status": "observed_text", **evidence})
        elif any(0xE000 <= ord(c) <= 0xF8FF for c in text):
            fields["printed_page_number"].append({"value": None, "status": "dynamic_folio_unresolved", **evidence})
        elif text and len(text) <= 20 and not any(c.isdigit() for c in text):
            fields["publisher" if "신문" in text else "section_name"].append({"value": text, "status": "candidate", **evidence})
    return {"fields": fields, "document_page_address": page.get("page_address"),
            "parent_text_evidence_available": "parent_text" in page,
            "current_job_instructions": [], "template_reference": None,
            "semantics": "independent observed fields; job instructions/reference issue never replace source observations"}


def extract_page(page, stories, spacing, number, budget):
    nodes, by_item = [], {}
    elements = page["elements"]
    element_by_item = {e["item_id"]: e for e in elements}
    parent_text = page.get("parent_text", [])
    if len(elements) + len(parent_text) > MAX_NODES:
        raise ValueError("article graph node limit exceeded")
    for element in elements + parent_text:
        if not budget.spend() or budget.nodes >= MAX_NODES:
            budget.truncated = True
            break
        budget.nodes += 1
        box = rectangle(element["bounds_pt"])
        sid = element.get("story_id")
        story = stories.get(sid, {})
        excerpt=element.get('text_excerpt',story.get('text_excerpt',''))
        if not isinstance(excerpt,str):raise ValueError('invalid article text excerpt')
        rendered = element.get("rendered") or {}
        shown = rendered.get("story_range")
        formats = []
        formats_truncated = False
        for span in story.get("spans", []):
            if not budget.spend():
                break
            if shown and (span["range"]["end"] <= shown["start"] or span["range"]["start"] >= shown["end"]):
                continue
            if len(formats) < 128 and budget.formats < MAX_NODES:
                budget.formats += 1
                formats.append({"role_hint": span_role(span), "source_range": span["range"],
                    "paragraph_style": span["paragraph_style"], "character_style": span["character_style"], "format": span["format"]})
            else:
                formats_truncated = True
                budget.truncated = True
        scope = element.get("source_scope", "document_page")
        node = {"node_id": f"p{number}/{scope}/item-{element['item_id']}", "item_id": element["item_id"],
                "kind": element["kind"], "story_id": sid, "source_scope": scope, "bounds_pt": box,
                "role_hints": sorted({f["role_hint"] for f in formats}), "format_observations": formats,
                "text_excerpt": excerpt[:512],
                "text_excerpt_truncated": story.get("text_excerpt_truncated", False),
                "line_count": rendered.get("line_count"), "story_range": shown,
                "group_id": element.get("group_id"), "role_status": "source_style_candidate"}
        node["source_address"]={k:element.get(k) for k in ('parent_spread_index_0based','parent_page_index_0based','overrides_parent_item_id')}
        node["format_observations_truncated"] = formats_truncated or budget.truncated
        if element["kind"] == "graphic":
            node["graphic_display"] = image_display(element)
            node["asset_metadata"] = (element.get("layout") or {}).get("graphic")
        nodes.append(node)
        if scope == "document_page":
            by_item[element["item_id"]] = node
    articles, relations = [], []

    def add(kind, source, target, status, evidence, level="candidate"):
        if budget.relations >= MAX_RELATIONS:
            budget.truncated = True
            return
        budget.relations += 1
        relations.append({"kind": kind, "from": source, "to": target, "status": status,
                          "confidence": confidence(level, "explicit_source" if level == "direct" else "uncalibrated_heuristic"), "evidence": evidence})

    for sid, story in stories.items():
        if not budget.spend(len(story["frame_ids"])):
            break
        local = [by_item[i] for i in story["frame_ids"] if i in by_item]
        if not local:
            continue
        for left, right in zip(story["frame_ids"], story["frame_ids"][1:]):
            if left in by_item or right in by_item:
                add("source_thread_next", f"story-{sid}/frame-{left}", f"story-{sid}/frame-{right}", "observed_source_thread",
                    {"story_id": sid, "ordered_frame_ids": [left, right], "spatial_distance_does_not_break_thread": True}, "direct")
        role_set = {r for n in local for r in n["role_hints"]}
        if "body" not in role_set:
            continue
        aid = f"article-story-{sid}"
        articles.append({"article_id": aid, "body_story_id": sid, "status": "needs_review", "approved": False,
            "label_candidate": story.get("text_excerpt", "")[:80], "body_frame_ids_in_source_order": story["frame_ids"],
            "body_regions_on_page": [n["bounds_pt"] for n in local], "body_node_ids": [n["node_id"] for n in local],
            "unobserved_frame_ids": [i for i in story["frame_ids"] if i not in by_item],
            "text_orientation":"vertical" if story.get("vertical") else "horizontal",
            "membership_candidates": [], "hierarchy": {"importance": "unresolved", "basis": "position, regions, columns, images and neighbors retained independently of font size"}})
        source_positions = {item: i for i, item in enumerate(story["frame_ids"])}
        for n in local:
            add("body_frame_of_story", n["node_id"], aid, "observed_story_membership",
                {"story_id": sid, "source_index": source_positions[n["item_id"]], "article_boundary": "candidate"}, "direct")
            for fmt in n["format_observations"]:
                if fmt["role_hint"] == "byline":
                    add("byline_span_of_story", n["node_id"], aid, "source_style_candidate", {"story_id": sid, **fmt})
    article_tokens = {a["article_id"]: tokens(stories[a["body_story_id"]].get("text_excerpt", "")) for a in articles}
    frequency = Counter(token for ts in article_tokens.values() for token in ts)
    article_by_id = {a["article_id"]: a for a in articles}
    for n in nodes:
        if n["source_scope"] != "document_page":
            continue
        roles = [r for r in n["role_hints"] if r in {"heading", "subheading", "caption", "byline"}]
        if n["kind"] == "graphic":
            roles = ["photo_or_artwork"]
        if not roles or "body" in n["role_hints"]:
            continue
        asset = n.get("asset_metadata") or {}
        ts = tokens(n["text_excerpt"] + " " + str(asset.get("asset_name") or ""))
        ranked = []
        for article in articles:
            if not budget.spend(len(article["body_frame_ids_in_source_order"])):
                break
            bodies = [by_item[i] for i in article["body_frame_ids_in_source_order"] if i in by_item]
            a = article["article_id"]
            shared = sorted(t for t in ts & article_tokens[a] if frequency[t] == 1)
            grouped = any(n["group_id"] is not None and n["group_id"] == b["group_id"] for b in bodies)
            distance = min((math.hypot(max(0, b["bounds_pt"][0] - n["bounds_pt"][2], n["bounds_pt"][0] - b["bounds_pt"][2]),
                max(0, b["bounds_pt"][1] - n["bounds_pt"][3], n["bounds_pt"][1] - b["bounds_pt"][3])) for b in bodies), default=1e9)
            if not shared and not grouped and distance > 72:
                continue
            score = 4 * min(3, len(shared)) + 3 * grouped + 1 / (1 + distance / 72)
            ranked.append((score, a, {"unique_shared_terms": shared[:12], "shared_group": grouped, "distance_to_body_regions_pt": distance,
                "geometry_only_never_confirms_ownership": True, "title_can_follow_photo": True}))
        ranked.sort(key=lambda r: (-r[0], r[1]))
        for rank, (score, aid, evidence) in enumerate(ranked[:3], 1):
            confident = rank == 1 and (evidence["unique_shared_terms"] or evidence["shared_group"]) and (len(ranked) == 1 or score - ranked[1][0] > 1)
            state = "strong_candidate" if confident else "unresolved_candidate"
            for role in roles:
                add(f"{role}_of_article", n["node_id"], aid, state, evidence | {"rank": rank}, "high_candidate" if confident else "candidate")
            article = article_by_id[aid]
            article["membership_candidates"].append({"node_id": n["node_id"], "roles": roles, "status": state})
            if confident and "heading" in roles:
                article["label_candidate"] = n["text_excerpt"]
    # Captions can occur above a title. Only explicit live-caption references are direct facts.
    captions = [n for n in nodes if "caption" in n["role_hints"]]
    for image in [n for n in nodes if n["kind"] == "graphic"]:
        for caption in captions:
            if not budget.spend():
                break
            raw = element_by_item.get(caption["item_id"], {})
            explicit = (raw.get("layout") or {}).get("live_caption_source_item_id") == image["item_id"]
            i, c = image["bounds_pt"], caption["bounds_pt"]
            overlap = max(0, min(i[2], c[2]) - max(i[0], c[0]))
            gap = max(0, c[1] - i[3], i[1] - c[3])
            if explicit or (overlap >= min(i[2]-i[0], c[2]-c[0]) * .5 and gap <= 36):
                add("caption_of_image", caption["node_id"], image["node_id"], "observed_live_caption_reference" if explicit else "needs_review",
                    {"live_caption_reference": explicit, "frame_gap_pt": gap, "horizontal_overlap_pt": overlap}, "direct" if explicit else "candidate")
    component_geometry(articles,nodes,element_by_item,budget)
    separators = separator_roles(page, spacing, articles, budget)
    quality = quality_findings(page, elements, by_item, articles, separators, budget)
    return {"document_page_index": number, "nodes": nodes, "articles": articles, "relations": relations,
        "separator_roles": separators, "page_identity": identity(nodes, page), "editorial_quality": quality,
        "technical_checks": {"overset": "see existing source-story quality; zero overset is not an editorial-quality verdict"},
        "reading_order": {"within_story": "source_thread_next edges", "between_articles": "unresolved", "pdf_object_order_used": False},
        "limits": {"truncated": budget.truncated}}


def component_geometry(articles,nodes,elements,budget):
    by_node={n['node_id']:n for n in nodes}
    for article in articles:
        parts={r:[] for r in ('heading','subheading','caption','photo_or_artwork','byline')}
        article['component_geometry_truncated']=False
        for member in article['membership_candidates']:
            if member['status']!='strong_candidate':continue
            n=by_node[member['node_id']]
            for role in member['roles']:
                if role not in parts:continue
                if len(parts[role])>=64:
                    article['component_geometry_truncated']=True
                    continue
                e=elements.get(n['item_id'],{});r=n['bounds_pt']
                parts[role].append({'node_id':n['node_id'],'bounds_pt':r,'width_pt':r[2]-r[0],'height_pt':r[3]-r[1],
                    'line_count':n['line_count'],'line_widths_pt':[l['bounds_pt'][2]-l['bounds_pt'][0] for l in (e.get('rendered')or{}).get('lines',[])],
                    'ownership_status':'candidate','format_observations':n['format_observations']})
        article['component_geometry']=parts
        body_ids=article['body_frame_ids_in_source_order']
        first=elements.get(body_ids[0]) if body_ids else None
        article['body_start']={'item_id':body_ids[0],'bounds_pt':first['bounds_pt'] if first else None,
            'basis':'first source-thread frame, not minimum y or PDF object order'} if body_ids else None
        columns=[]
        for item in body_ids:
            e=elements.get(item)
            if e is None:continue
            measured=(e.get('rendered')or{}).get('columns_pt')
            for index,bounds in enumerate(measured or [e['bounds_pt']]):
                if not budget.spend():break
                columns.append({'item_id':item,'column_index':index,'bounds_pt':bounds,
                    'basis':'composed_text_column' if measured else 'frame_aabb; insets/multiple columns unmeasured'})
        article['body_columns']=columns
        article['hierarchy']['body_column_count_observed']=len(columns)
        article['photo_alignment']=[]
        for photo in parts['photo_or_artwork']:
            n=by_node[photo['node_id']];display=n['graphic_display'];r=display.get('visible_bounds_pt')
            measured=r is not None
            if r is None:r=n['bounds_pt']
            candidates=[c for c in columns if c['bounds_pt'][0]>=r[0]-5 and c['bounds_pt'][2]<=r[2]+5]
            target=union([c['bounds_pt'] for c in candidates])
            article['photo_alignment'].append({'photo_node_id':n['node_id'],'image_bounds_pt':r,
                'image_bounds_status':'measured_visible_footprint' if measured else 'frame_proxy; visible image bounds unmeasured',
                'body_column_group':candidates,'body_column_group_bounds_pt':target,
                'left_delta_pt':r[0]-target[0] if target else None,'right_delta_pt':r[2]-target[2] if target else None,
                'status':'review_candidate','article_membership':'candidate'})
        article['relative_positions']=[]
        for p in parts['photo_or_artwork']:
            for h in parts['heading']:
                if not budget.spend() or len(article['relative_positions'])>=1024:
                    article['component_geometry_truncated']=True
                    break
                article['relative_positions'].append({'photo_node_id':p['node_id'],'heading_node_id':h['node_id'],
                    'position':'above' if p['bounds_pt'][3]<=h['bounds_pt'][1] else 'below' if p['bounds_pt'][1]>=h['bounds_pt'][3] else 'overlapping_vertical_ranges',
                    'basis':'source frame geometry; ownership remains candidate'})
        neighbors=[]
        for other in articles:
            if other is article:continue
            if not budget.spend(len(article['body_regions_on_page'])*len(other['body_regions_on_page'])):break
            distance=min(math.hypot(max(0,b[0]-a[2],a[0]-b[2]),max(0,b[1]-a[3],a[1]-b[3])) for a in article['body_regions_on_page'] for b in other['body_regions_on_page'])
            neighbors.append({'article_id':other['article_id'],'distance_between_body_regions_pt':distance,'status':'geometric_candidate'})
        article['hierarchy']['neighbor_regions']=sorted(neighbors,key=lambda n:n['distance_between_body_regions_pt'])[:4]


def separator_roles(page, spacing, articles, budget):
    result = []
    all_regions = [b for a in articles for b in a["body_regions_on_page"]]
    content = union(all_regions)
    for rule in spacing.get("separators", []):
        if not budget.spend():
            break
        start, end = rule["centerline_pt"]
        horizontal = rule["orientation"] == "horizontal"
        x0, x1 = sorted((start[0], end[0]));y0,y1 = sorted((start[1],end[1]))
        length = math.hypot(end[0]-start[0], end[1]-start[1])
        adjacent, crossed = [], []
        for article in articles:
            sides = set()
            for b in article["body_regions_on_page"]:
                if not budget.spend():
                    break
                if horizontal and min(x1,b[2]) > max(x0,b[0]):
                    if b[1] < y0 < b[3]: crossed.append(article["article_id"])
                    elif 0 <= y0-b[3] <= 150: sides.add("above")
                    elif 0 <= b[1]-y0 <= 150: sides.add("below")
                elif not horizontal and min(y1,b[3]) > max(y0,b[1]):
                    if b[0] < x0 < b[2]: crossed.append(article["article_id"])
                    elif 0 <= x0-b[2] <= 72: sides.add("left")
                    elif 0 <= b[0]-x0 <= 72: sides.add("right")
            if sides: adjacent.append({"article_id":article["article_id"],"sides":sorted(sides),"status":"geometric_candidate"})
        role = "box_border" if rule.get("edge") else "header_decoration_candidate" if y1 < page["height_pt"]*.1 else "article_separator_candidate" if adjacent else "unresolved"
        result.append({**rule,"length_pt":length,"role":role,"role_status":"observed_border_geometry" if rule.get("edge") else "needs_review",
            "confidence":confidence("direct" if rule.get("edge") else "candidate","source_geometry"),
            "scope":"full_content_width_candidate" if horizontal and content and x0 <= content[0]+3 and x1 >= content[2]-3 else "limited_extent",
            "adjacent_article_regions":adjacent,"crossed_body_article_ids":sorted(set(crossed)),
            "partition_page":False,"evidence":{"bounds_are_not_extended_beyond_endpoints":True,"image_internal_lines_analyzed":False}})
    return result


def quality_findings(page, elements, by_item, articles, separators, budget):
    findings = []
    element_by_item = {e["item_id"]: e for e in elements}
    for article in articles:
        if article["text_orientation"]=="vertical":
            findings.append({"kind":"vertical_flow_quality_unmeasured","article_id":article["article_id"],"status":"unmeasured"})
            continue
        short = []
        for item in article['body_frame_ids_in_source_order']:
            e=element_by_item.get(item)
            if e is None:continue
            rendered=e.get('rendered') or {};groups={}
            if rendered.get('lines_complete'):
                for line in rendered.get('lines',[]):
                    if not budget.spend():break
                    groups[line['column_index']]=groups.get(line['column_index'],0)+1
            elif e.get('text_columns',1)==1 and rendered.get('line_count') is not None:
                groups[0]=rendered['line_count']
            for column,count in groups.items():
                if 0<count<8:short.append({'item_id':item,'column_index':column,'line_count':count})
                else:
                    if len(short)>=2:findings.append({'kind':'consecutive_short_body_columns','article_id':article['article_id'],
                        'columns':short,'status':'needs_review','order_basis':'source thread and composition line order, not PDF object order'})
                    short=[]
        if len(short)>=2:findings.append({'kind':'consecutive_short_body_columns','article_id':article['article_id'],
            'columns':short,'status':'needs_review','order_basis':'source thread and composition line order, not PDF object order'})
        for item in article["body_frame_ids_in_source_order"]:
            e = element_by_item.get(item)
            if e is None: continue
            rendered = e.get("rendered") or {};box=e["bounds_pt"]
            ink=rendered.get("glyph_ink_bounds_pt")
            if ink is None or not rendered.get("glyph_ink_bounds_complete",False):
                continue
            occupied=[]
            for b in ink:
                if not budget.spend():break
                r=intersection(rectangle(b),box)
                if r:occupied.append(r)
            if not occupied:continue
            end=max(b[3] for b in occupied)
            boundaries=[r for r in separators if r["orientation"]=="horizontal" and min(r["centerline_pt"][1][0],box[2])-max(r["centerline_pt"][0][0],box[0])>0
                and end < r["centerline_pt"][0][1] <= box[3]+150]
            bottom=min((r["centerline_pt"][0][1] for r in boundaries), default=box[3])
            if bottom-end>=36:
                region=[box[0],end,box[2],bottom];remaining=[region];photo_status='measured_geometric_footprints'
                for photo in elements:
                    if not budget.spend():break
                    if photo.get('kind')!='graphic':continue
                    display=image_display(photo);visible=display.get('visible_bounds_pt')
                    if visible is None:
                        if display.get('status')=='unmeasured' and intersection(region,photo['bounds_pt']):photo_status='unmeasured_photo_clipping'
                        continue
                    fragments=[]
                    for fragment in remaining:
                        if not budget.spend():break
                        fragments.extend(subtract_rect(fragment,visible))
                        if len(fragments)>64:photo_status='fragment_budget_exceeded';break
                    if photo_status=='fragment_budget_exceeded':break
                    remaining=fragments
                if not remaining and photo_status=='measured_geometric_footprints':continue
                findings.append({"kind":"large_body_tail_space","article_id":article["article_id"],"item_id":item,"bounds_pt":[box[0],end,box[2],bottom],
                    "height_pt":bottom-end,"status":"needs_review","purpose":"unresolved","basis":"composed ink clipped to body frame; separator endpoints honored",
                    "photo_exclusion_status":photo_status,"remaining_regions_after_photo_exclusion":remaining if photo_status=='measured_geometric_footprints' else None,
                    "photo_exclusion":"visible geometric footprints only; never transformed/unclipped image bounds; no empty-space purpose inferred"})
    for n in by_item.values():
        if "heading" not in n["role_hints"]:continue
        e=element_by_item.get(n["item_id"],{});lines=(e.get("rendered")or{}).get("lines",[])
        if n["line_count"]==1 and n["bounds_pt"][2]-n["bounds_pt"][0]>.7*page["width_pt"]:
            findings.append({"kind":"long_single_line_heading","node_id":n["node_id"],"status":"needs_review","threshold":"frame width > 70% page; diagnostic, not policy"})
        if len(lines)>1:
            widths=[v["bounds_pt"][2]-v["bounds_pt"][0] for v in lines]
            if max(widths[:-1],default=0)>0 and widths[-1]<.25*max(widths[:-1]):
                findings.append({"kind":"short_heading_final_line","node_id":n["node_id"],"status":"needs_review","widths_pt":widths})
    for rule in separators:
        if rule["crossed_body_article_ids"]:
            findings.append({"kind":"separator_crosses_article_body_region","item_id":rule["item_id"],"article_ids":rule["crossed_body_article_ids"],"status":"needs_review","rule_extent":rule["centerline_pt"],"article_threads_preserved":True})
    return {"verdict":"requires_editorial_review","findings":findings,"technical_pass_implies_editorial_pass":False,
        "heuristics":{"large_tail_min_pt":36,"short_column_max_lines_exclusive":8},"limits":{"truncated":budget.truncated}}


def extract_article_graph(report, spacing_pages):
    budget=Budget();stories={s["story_id"]:s for s in report["stories"]}
    pages=[extract_page(page,stories,spacing,number,budget) for number,(page,spacing) in enumerate(zip(report["pages"],spacing_pages),1)]
    return {"schema_version":1,"pages":pages,"limits":{"work":budget.work,"maximum_work":MAX_WORK,"truncated":budget.truncated},
        "semantics":"observations and unapproved relationship candidates only; source threads do not certify article boundaries; no global policies generated"}


def graph_record_count(page):
    return sum(len(page.get(k,[])) for k in ('nodes','articles','relations','separator_roles'))+len(page.get('editorial_quality',{}).get('findings',[]))
