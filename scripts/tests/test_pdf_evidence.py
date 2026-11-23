"""Synthetic PDF geometry regressions; no newspaper assets or external fonts."""
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest
import sys
from unittest.mock import patch

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import pdf_evidence as PDF
from workspace_paths import TMP_ROOT


class GeometryTests(unittest.TestCase):
    def test_subset_names_only_strip_the_pdf_prefix(self):
        self.assertEqual(PDF.normal_font('ABCDEF+Example-Bold'),'Example-Bold')
        self.assertEqual(PDF.normal_font('UVWXYZ+Example-Bold'),'Example-Bold')
        self.assertEqual(PDF.normal_font('Example+Bold'),'Example+Bold')

    def test_polygon_clipping_and_empty_intersections(self):
        points=[(0,0),(100,0),(100,287),(0,287)]
        self.assertEqual(PDF.box(PDF.clip_polygon(points,[0,40,100,235])),[0,40,100,235])
        self.assertEqual(PDF.clip_polygon(points,[100,0,110,200]),[])


@unittest.skipUnless(all(importlib.util.find_spec(p) for p in ('pypdf','pdfplumber','reportlab','PIL')),'requires bundled PDF runtime')
class PDFTests(unittest.TestCase):
    def setUp(self):
        from PIL import Image
        from reportlab.lib.utils import ImageReader
        TMP_ROOT.mkdir(exist_ok=True)
        self.temp=tempfile.TemporaryDirectory(dir=TMP_ROOT)
        self.root=Path(self.temp.name)
        self.image=ImageReader(Image.new('RGB',(960,720),(120,130,140)))

    def tearDown(self):self.temp.cleanup()

    def canvas(self,name='synthetic.pdf'):
        from reportlab.pdfgen.canvas import Canvas
        self.path=self.root/name
        return Canvas(str(self.path),pagesize=(1120,1576),pageCompression=1)

    def test_drawn_height_is_not_visible_height_and_graphics_state_restores(self):
        c=self.canvas();c.saveState();p=c.beginPath();p.rect(70,1000,382.677,195);c.clipPath(p,stroke=0,fill=0)
        c.drawImage(self.image,70,954,382.677,287);c.restoreState()
        c.drawImage(self.image,700,500,100,75);c.save()
        report=PDF.inspect_pdf(self.path)
        a,b=report['images']
        self.assertEqual(a['pdf_embedded_pixels'],[960,720])
        self.assertEqual(a['source_asset_pixels'],None)
        self.assertAlmostEqual(a['drawn_bounds_pt'][3]-a['drawn_bounds_pt'][1],287,places=4)
        self.assertAlmostEqual(a['visible_bounds_pt'][3]-a['visible_bounds_pt'][1],195,places=4)
        self.assertAlmostEqual(b['visible_bounds_pt'][3]-b['visible_bounds_pt'][1],75,places=4)

    def test_already_closed_rectangle_followed_by_closepath_and_filled_rule(self):
        c=self.canvas();p=c.beginPath();p.moveTo(70,1000);p.lineTo(453,1000);p.lineTo(453,1195);p.lineTo(70,1195);p.lineTo(70,1000);p.close()
        c.clipPath(p,stroke=0,fill=0);c.drawImage(self.image,70,954,383,287)
        c.rect(70,1050,380,1,stroke=0,fill=1);c.save();report=PDF.inspect_pdf(self.path)
        self.assertAlmostEqual(report['images'][0]['visible_bounds_pt'][3]-report['images'][0]['visible_bounds_pt'][1],195)
        self.assertEqual(report['separators'][0]['source_kind'],'thin_filled_rectangle')

    def test_curved_clip_is_unmeasured_not_a_false_image_overlap(self):
        c=self.canvas();p=c.beginPath();p.circle(200,1100,80);c.clipPath(p,stroke=0,fill=0)
        c.drawImage(self.image,100,1000,300,225);c.save()
        image=PDF.inspect_pdf(self.path)['images'][0]
        self.assertEqual(image['visibility_status'],'unmeasured')
        self.assertIsNone(image['visible_bounds_pt'])

    def test_nested_form_bbox_clip_is_respected(self):
        c=self.canvas();c.beginForm('photo',0,0,100,195);c.drawImage(self.image,0,0,100,287);c.endForm()
        c.saveState();c.translate(50,500);c.doForm('photo');c.restoreState();c.save()
        image=PDF.inspect_pdf(self.path)['images'][0]
        self.assertEqual(image['source_scope'],'pdf_form')
        self.assertAlmostEqual(image['visible_bounds_pt'][3]-image['visible_bounds_pt'][1],195)

    def test_same_baseline_titles_are_not_merged_across_a_gutter_and_partial_rules_stay_partial(self):
        c=self.canvas();c.setFont('Helvetica',29);c.drawString(70,900,'Left headline');c.drawString(666,900,'Right headline')
        for y,x1,x2 in ((639,70,1049),(1118,70,642),(1266,666,1049)):c.line(x1,1576-y,x2,1576-y)
        c.save();report=PDF.inspect_pdf(self.path)
        self.assertEqual(len(report['text_lines']),2)
        self.assertTrue(all(v['font_size_pt']==29 for v in report['text_lines']))
        self.assertEqual([round(v['length_pt']) for v in report['separators']],[979,572,383])
        self.assertEqual([round(v['centerline_pt'][0][1]) for v in report['separators']],[639,1118,1266])

    def test_worker_is_bounded_and_produces_the_same_geometry(self):
        c=self.canvas();c.drawImage(self.image,70,1000,382.677,195);c.save()
        result=PDF.bounded_inspect(self.path,work=self.root/'worker')
        self.assertEqual(result['images'][0]['pdf_embedded_pixels'],[960,720])
        self.assertTrue(Path(result['worker_log']).is_file())

    def test_operator_budget_failure_is_explicit(self):
        c=self.canvas();c.line(10,10,100,10);c.save()
        with patch.object(PDF,'MAX_OPS',1):
            with self.assertRaisesRegex(ValueError,'operator budget'):PDF.inspect_pdf(self.path)


if __name__=='__main__':unittest.main()
