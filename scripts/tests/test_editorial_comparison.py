"""Comparison semantics, using only synthetic observations."""
import copy
from pathlib import Path
import sys
import unittest

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import compare_editorial as COMPARE
from test_article_graph import report,story,frame


def native_report():
    data=report();data['fonts']=[]
    for s in data['stories']:
        s['text_bytes']=len(s['text_excerpt'].encode());s['rendered_overset_characters']=0
    data['pages'][0]['elements'][-1]['layout']['graphic'].update(natural_size_pt=[960,720],
        graphic_to_frame_transform=[1,0,0,1,0,0],crop_amounts_pt=[0,0,0,0])
    return data


def pdf():
    return {'source_pdf':'synthetic.pdf','sha256':'0'*64,'width_pt':1000,'height_pt':1500,'images':[],
        'text_lines':[{'line_id':'header','text':'Education','bounds_pt':[700,20,900,40],'font_name':'Synthetic','font_size_pt':15},
          {'line_id':'issue','text':'1867호','bounds_pt':[50,20,200,40],'font_name':'Synthetic','font_size_pt':11}],
        'separators':[]}


class ComparisonTests(unittest.TestCase):
    def test_job_issue_change_does_not_explain_a_section_change_or_modify_policy(self):
        original,edited=pdf(),pdf();edited['text_lines'][0]['text']='General';edited['text_lines'][1]['text']='1900호'
        context={'current_instructions':[{'field':'issue_number','value':1900,'source':'explicit user instruction'}],
                 'template_reference':{'issue':1861,'section_name':'General','source':'selected template'}}
        policy=Path(__file__).resolve().parents[2]/'corpus/editorial-rules.txt'
        before=policy.read_bytes() if policy.is_file() else None
        result=COMPARE.compare(native_report(),native_report(),original,edited,job=context)
        changes={c['field']:c for c in result['identity_changes']}
        self.assertEqual(changes['issue_number']['status'],'explicit_job_change')
        self.assertEqual(changes['section_name']['status'],'requires_review')
        self.assertEqual(changes['section_name']['template_reference']['issue'],1861)
        self.assertEqual(result['current_job'],context)
        self.assertFalse(result['edited']['article_graph']['editorial_quality']['technical_pass_implies_editorial_pass'])
        if before is not None:self.assertEqual(policy.read_bytes(),before)
        context['current_instructions'][0]['value']=1901
        result=COMPARE.compare(native_report(),native_report(),original,edited,job=context)
        change=next(c for c in result['identity_changes']if c['field']=='issue_number')
        self.assertEqual(change['status'],'job_instruction_mismatch')

    def test_unclipped_image_intersection_is_not_an_overlap_finding(self):
        data=pdf();data['images']=[{'image_id':'photo','visibility_status':'measured_rectangular_clipping',
            'drawn_bounds_pt':[0,0,100,287],'visible_bounds_pt':[0,0,100,195]}]
        data['text_lines']=[{'line_id':'body','bounds_pt':[0,200,100,220]}]
        result=COMPARE.photo_overlaps(data)
        self.assertEqual(result['visible_overlap_candidates'],[])
        self.assertEqual(len(result['drawn_only_overlaps_ignored']),1)
        data['images'][0]['visibility_status']='unmeasured';data['images'][0]['visible_bounds_pt']=None
        result=COMPARE.photo_overlaps(data)
        self.assertEqual(result['visible_overlap_candidates'],[])
        self.assertEqual(result['unmeasured_images'],['photo'])

    def test_technical_counts_are_scoped_to_the_selected_native_page(self):
        data=native_report();other=copy.deepcopy(data['pages'][0]);other['elements']=[]
        data['pages'].append(other);data['stories'].append(story(90,[900],'Other page'))
        data['stories'][-1]['rendered_overset_characters']=999
        result=COMPARE.compare(data,native_report(),pdf(),pdf())
        self.assertEqual(result['technical_checks']['reference_overset_characters'],0)
        with self.assertRaisesRegex(ValueError,'one-based'):COMPARE.compare(data,data,pdf(),pdf(),0,1)


if __name__=='__main__':unittest.main()
