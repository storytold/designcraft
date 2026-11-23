"""Synthetic article relationships; no newspaper text, photographs or fonts."""
import copy
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import article_graph as GRAPH
from layout_relations import role_hint


def story(sid,frames,text,style='본문'):
    return {'story_id':sid,'frame_ids':frames,'text_excerpt':text,'text_excerpt_truncated':False,
        'spans':[{'range':{'start':0,'end':len(text.encode())},'paragraph_style':style,'character_style':'[None]',
                  'format':{'font_size_pt':29 if style=='제목' else 12 if style=='부제목' else 11,'font_family':'Synthetic'}}]}


def frame(item,sid,bounds):
    return {'item_id':item,'story_id':sid,'kind':'text','bounds_pt':bounds,'group_id':None}


def report():
    return {'stories':[story(1,[10,11],'AlphaSchool sample body'),story(2,[20],'AlphaSchool headline','제목'),
        story(3,[21],'AlphaSchool subtitle','부제목'),story(4,[22],'AlphaSchool photograph','사진설명')],
        'pages':[{'width_pt':1000,'height_pt':1500,'elements':[frame(10,1,[50,400,250,900]),frame(11,1,[700,1300,950,1450]),
            frame(20,2,[50,300,500,340]),frame(21,3,[50,350,500,380]),frame(22,4,[50,270,500,285]),
            {'item_id':30,'kind':'graphic','story_id':None,'bounds_pt':[50,100,500,265],
             'layout':{'graphic':{'asset_name':'AlphaSchool.png'}}}]}]}


def run(data,spacing=None):
    return GRAPH.extract_article_graph(data,[spacing or {'separators':[]}])['pages'][0]


class ArticleGraphTests(unittest.TestCase):
    def test_distant_frames_keep_one_source_thread_and_all_roles_above_or_below_title(self):
        result=run(report());article=result['articles'][0]
        self.assertEqual(article['body_frame_ids_in_source_order'],[10,11])
        edge=next(e for e in result['relations'] if e['kind']=='source_thread_next')
        self.assertEqual(edge['confidence']['level'],'direct')
        roles={e['kind'] for e in result['relations'] if e['to']==article['article_id']}
        self.assertTrue({'heading_of_article','subheading_of_article','caption_of_article','photo_or_artwork_of_article'}.issubset(roles))
        photo=next(e for e in result['relations'] if e['kind']=='photo_or_artwork_of_article')
        self.assertEqual(photo['status'],'strong_candidate')
        self.assertFalse(result['reading_order']['pdf_object_order_used'])
        self.assertFalse(article['approved'])

    def test_subtitle_is_not_classified_as_a_title(self):
        s=story(1,[1],'Subtitle','부제목')
        self.assertEqual(role_hint(s),'subheading')
        self.assertEqual(GRAPH.span_role(s['spans'][0]),'subheading')

    def test_proximity_without_ownership_signals_stays_unresolved(self):
        data=report();data['pages'][0]['elements'][-1]['layout']['graphic']['asset_name']='generic.png'
        data['pages'][0]['elements'][-1]['bounds_pt']=[50,200,500,390]
        result=run(data)
        photo=next(e for e in result['relations'] if e['kind']=='photo_or_artwork_of_article')
        self.assertEqual(photo['status'],'unresolved_candidate')
        self.assertTrue(photo['evidence']['geometry_only_never_confirms_ownership'])

    def test_partial_rule_does_not_partition_a_distant_story_or_become_full_width(self):
        rule={'item_id':50,'orientation':'horizontal','centerline_pt':[[50,1118],[500,1118]],
              'source_scope':'document_page','edge':None,'paint_bounds_pt':[50,1117.5,500,1118.5]}
        result=run(report(),{'separators':[rule]});separator=result['separator_roles'][0]
        self.assertEqual(separator['length_pt'],450)
        self.assertEqual(separator['scope'],'limited_extent')
        self.assertFalse(separator['partition_page'])
        self.assertEqual(len(result['articles']),1)

    def test_parent_header_identity_and_document_override_provenance_are_distinct(self):
        data=report();data['pages'][0]['parent_text']=[{'item_id':80,'story_id':99,'kind':'text','bounds_pt':[700,30,900,60],
            'text_excerpt':'교육','source_scope':'parent_page','parent_spread_index_0based':2,'parent_page_index_0based':0}]
        data['stories'].append(story(5,[81],'1900호','Header'))
        data['pages'][0]['elements'].append(frame(81,5,[50,30,200,60])|{'overrides_parent_item_id':82})
        result=run(data);identity=result['page_identity']
        self.assertEqual(identity['fields']['section_name'][0]['source_scope'],'parent_page')
        self.assertEqual(identity['fields']['issue_number'][0]['value'],1900)
        self.assertEqual(identity['current_job_instructions'],[])
        parent=next(n for n in result['nodes'] if n['item_id']==80)
        self.assertEqual(parent['source_address']['parent_spread_index_0based'],2)
        current=next(n for n in result['nodes'] if n['item_id']==81)
        self.assertEqual(current['source_address']['overrides_parent_item_id'],82)

    def test_zero_overset_is_not_an_editorial_verdict_and_blank_tail_is_measured(self):
        data=report();body=data['pages'][0]['elements'][0];body['bounds_pt']=[50,300,250,545]
        body['rendered']={'line_count':5,'glyph_ink_bounds_complete':True,'glyph_ink_bounds_pt':[[60,420,240,431]]}
        data['stories'][0]['rendered_overset_characters']=0
        result=run(data);finding=next(f for f in result['editorial_quality']['findings'] if f.get('item_id')==10)
        self.assertEqual(finding['height_pt'],114)
        self.assertEqual(finding['purpose'],'unresolved')
        self.assertFalse(result['editorial_quality']['technical_pass_implies_editorial_pass'])

    def test_visible_photo_footprint_is_subtracted_not_the_unclipped_drawing(self):
        data=report();body=data['pages'][0]['elements'][0];body['bounds_pt']=[50,300,250,545]
        body['rendered']={'line_count':5,'glyph_ink_bounds_complete':True,'glyph_ink_bounds_pt':[[60,420,240,431]]}
        photo=data['pages'][0]['elements'][-1];photo['bounds_pt']=[50,431,250,545]
        photo['graphic_display']={'status':'measured_rectangular_frame_clip','visible_bounds_pt':[50,431,250,500],
            'drawn_bounds_pt':[50,431,250,600]}
        finding=next(f for f in run(data)['editorial_quality']['findings'] if f.get('item_id')==10)
        self.assertEqual(finding['remaining_regions_after_photo_exclusion'],[[50,500,250,545]])

    def test_missing_clip_is_not_invented_and_work_limits_are_explicit(self):
        display=GRAPH.image_display(report()['pages'][0]['elements'][-1])
        self.assertEqual(display['status'],'unmeasured');self.assertIsNone(display['visible_bounds_pt'])
        with patch.object(GRAPH,'MAX_WORK',2):
            result=GRAPH.extract_article_graph(report(),[{'separators':[]}])
        self.assertTrue(result['limits']['truncated'])

    def test_short_columns_inside_one_frame_keep_composition_order(self):
        data=report();e=data['pages'][0]['elements'][0];e['text_columns']=2
        e['rendered']={'line_count':4,'lines_complete':True,'lines':[
            {'column_index':c,'bounds_pt':[50,400,100,411]} for c in (1,1,0,0)]}
        result=run(data)
        finding=next(f for f in result['editorial_quality']['findings'] if f['kind']=='consecutive_short_body_columns')
        self.assertEqual([v['column_index']for v in finding['columns']],[1,0])


if __name__=='__main__':unittest.main()
