"""Public binary and XML regression documents, read through the built executable."""
import json
import os
from pathlib import Path
import subprocess
import unittest
from collections import Counter


@unittest.skipUnless(os.getenv("NATIVE_EXE") and os.getenv("POI_DIR"), "native samples")
class Features(unittest.TestCase):
    def read(self,name):
        result=subprocess.run([Path(os.environ["NATIVE_EXE"]).resolve(), Path(os.environ["POI_DIR"])/name],
                              capture_output=True,timeout=30)
        self.assertEqual(result.returncode,0,result.stdout[:300])
        return json.loads(result.stdout)

    def test_dps_timing(self):
        slides=self.read("case30.dps")["slides"]
        self.assertEqual([s["id"] for s in slides if not s["inherit"]["objects"]],[260])
        self.assertTrue(all(s["transition"]["advance_ms"]==0 and s["transition"]["advance_on_click"] for s in slides))
        self.assertTrue(all(s["master_chain"] and not s.get("unresolved_master") for s in slides))
        nodes=[n for s in slides for n in s["timeline"]]
        self.assertEqual(len(nodes),1265)
        self.assertEqual(Counter(n["behavior"] for n in nodes if "behavior" in n),
                         {"set":323,"effect":318,"animate":21})
        targets=[n for n in nodes if "shape_id" in n]
        self.assertEqual(len(targets),662)
        self.assertTrue(all(n["target_found"] for n in targets))
        self.assertEqual(len({n["shape_id"] for n in targets}),323)
        self.assertEqual(sum("filter" in n for n in nodes),318)
        for s in slides:
            for i,node in enumerate(s["timeline"]):
                self.assertTrue(node["parent"] is None or 0<=node["parent"]<i)

    def test_title_master(self):
        pages=self.read("slide_master.ppt")["slides"]
        self.assertEqual(pages[2]["master_chain"],[2147483651,2147483650])

    def test_ett_validation(self):
        s=self.read("case21.ett")["sheets"][0]
        rule=s["conditional_formats"][0]["rules"][0]
        self.assertEqual(rule["operator"],"greaterThan")
        self.assertEqual(rule["operands"][0]["cell"],"C57")
        dv,=s["validations"]
        self.assertEqual(dv["type"],"decimal")
        self.assertEqual(dv["prompt_title"],"Amount")
        self.assertEqual(len(dv["ranges"]),13)
        self.assertEqual(dv["operator"],"greaterThanOrEqual")
        self.assertEqual(dv["operands"],[{"number":0}])

    def test_ett_disjoint_ranges(self):
        groups=self.read("case25.ett")["sheets"][0]["conditional_formats"]
        self.assertEqual(groups[0]["ranges"],["F47","F40","F36:F37","F26","F42"])
        self.assertEqual(groups[0]["rules"][0]["operands"],[{"error":"#VALUE!"}])

    def test_ett_between(self):
        sheet=self.read("case27.ett")["sheets"][0]
        r=sheet["conditional_formats"][0]["rules"][0]
        self.assertEqual(r["operator"],"between")
        self.assertEqual(r["operands"],[{"number":25},{"number":29.9}])
        self.assertEqual(sheet["validations"][0]["ranges"],["C4"])

    def test_biff12_types(self):
        sheet=self.read("NewStyleConditionalFormattings.xls")["sheets"][0]
        groups=sheet["conditional_formats"]
        self.assertEqual(len(groups),18)
        self.assertEqual(sum(len(g["rules"]) for g in groups),19)
        self.assertTrue(all(g["expected"]==len(g["rules"]) for g in groups))
        self.assertTrue({"colorScale","dataBar","iconSet"} <= {r["type"] for g in groups for r in g["rules"]})

    def test_classic_comparisons(self):
        groups=self.read("WithConditionalFormatting.xls")["sheets"][0]["conditional_formats"]
        self.assertEqual(groups[0]["ranges"],["A1:A8"])
        self.assertEqual([r["operands"][0]["number"] for r in groups[0]["rules"]],[3,-3])

    def test_distinct_pivot_caches(self):
        doc=self.read("ExcelPivotTableSample.xlsx")
        _,a,b=doc["sheets"]
        left,=a["pivot_tables"]
        right,=b["pivot_tables"]
        self.assertEqual(left["name"],right["name"])
        self.assertNotEqual(left["cache_part"],right["cache_part"])
        self.assertEqual(len(doc["pivot_caches"]),2)
        self.assertEqual([left["range"],right["range"]],["A3:D7","A3:B6"])
        self.assertEqual(left["columns"][0]["field"],"2")
        self.assertEqual(right["filters"][0]["field"],"2")
        for pivot,values in [(left,["1","2","3"]),(right,["11","22","33"])]:
            self.assertEqual(pivot["fields"][2]["hidden_items"],["1"])
            self.assertEqual(pivot["values"][0]["field"],"1")
            self.assertEqual(pivot["values"][0]["aggregate"],"sum")
            cache=doc["pivot_caches"][pivot["cache_part"]]
            self.assertEqual([f["name"] for f in cache["fields"]],["Field1","Field2","Field3"])
            self.assertEqual([r[0]["shared_index"] for r in cache["records"]],[0,1,2])
            self.assertEqual([r[1]["value"] for r in cache["records"]],values)
        self.assertEqual(doc["pivot_caches"][left["cache_part"]]["range"],"A1:C4")
        self.assertEqual(doc["pivot_caches"][right["cache_part"]]["name"],"Tabelle1")

    def test_xml_rules(self):
        a,b,c=self.read("WithConditionalFormatting.xlsx")["sheets"][0]["conditional_formats"]
        self.assertEqual(a["ranges"],["A1:A8"])
        self.assertEqual([r["formulas"] for r in a["rules"]],[["3"],["-3"]])
        self.assertTrue(a["rules"][0]["stop_if_true"])
        self.assertEqual(b["rules"][0]["formulas"],["$A$8>5"])
        self.assertEqual(c["rules"][1]["formulas"],['"A"','"AAA"'])

    def test_layout_and_master(self):
        doc=self.read("WithMaster.pptx")
        a,b=doc["slides"]
        self.assertEqual(a["layout_part"],b["layout_part"])
        self.assertIn(doc["layouts"][a["layout_part"]]["master_part"],doc["masters"])
        title=a["shapes"][0]
        self.assertEqual(title["geometry_source"],"layout")
        self.assertEqual(title["box"],[762000,457200,7772400,1470025])
        footer=b["shapes"][-1]
        self.assertEqual(footer["geometry_source"],"master")
        self.assertEqual(footer["box"],[3124200,6356350,2895600,365125])
        self.assertEqual(b["shapes"][0]["text"],"")

    def test_validation_and_scale(self):
        from tempfile import TemporaryDirectory
        from openpyxl import Workbook
        from openpyxl.formatting.rule import ColorScaleRule
        from openpyxl.worksheet.datavalidation import DataValidation
        with TemporaryDirectory() as tmp:
            book=Workbook()
            sheet=book.active
            sheet["A1"]=7
            rule=DataValidation(type="whole",operator="between",formula1="1",formula2="10",allow_blank=True)
            sheet.add_data_validation(rule)
            rule.add("A1:A5")
            rule.add("B2")
            sheet.conditional_formatting.add("C1:C5",ColorScaleRule(
                start_type="min",start_color="FF0000",end_type="max",end_color="00FF00"))
            path=Path(tmp)/"rules.xlsx"
            book.save(path)
            result=self.read(path)["sheets"][0]
            dv,=result["validations"]
            self.assertEqual(set(dv["ranges"]),{"A1:A5","B2"})
            self.assertTrue(dv["allow_blank"])
            self.assertEqual(dv["formulas"],["1","10"])
            scale=result["conditional_formats"][0]["rules"][0]
            self.assertEqual([x["type"] for x in scale["thresholds"]],["min","max"])
            self.assertEqual([x["rgb"][-6:] for x in scale["colors"]],["FF0000","00FF00"])

    def test_transition_and_timing(self):
        from tempfile import TemporaryDirectory
        from zipfile import ZipFile
        from test_read import fixtures
        motion=b"""<p:transition advClick="0" advTm="2500"><p:push dir="l"/></p:transition>
          <p:timing><p:tnLst><p:par><p:cTn id="1"><p:childTnLst>
          <p:animEffect filter="fade" transition="in"><p:cBhvr>
          <p:cTn id="2" dur="500"><p:stCondLst><p:cond delay="300"/></p:stCondLst></p:cTn>
          <p:tgtEl><p:spTgt spid="2"/></p:tgtEl></p:cBhvr></p:animEffect>
          </p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"""
        with TemporaryDirectory() as tmp:
            root=Path(tmp)
            fixtures(root)
            with ZipFile(root/"deck.pptx") as src, ZipFile(root/"motion.pptx","w") as out:
                for part in src.namelist():
                    data=src.read(part)
                    if part=="ppt/slides/slide1.xml":
                        data=data.replace(b"</p:sld>",motion+b"</p:sld>")
                    out.writestr(part,data)
            page=self.read(root/"motion.pptx")["slides"][0]
            self.assertEqual(page["transition"]["effect"],"push")
            self.assertFalse(page["transition"]["advance_on_click"])
            self.assertEqual(page["transition"]["advance_ms"],2500)
            parent,child=page["timeline"]
            self.assertEqual(child["parent_id"],parent["id"])
            self.assertEqual(child["shape_id"],page["shapes"][0]["id"])
            self.assertEqual(child["duration"],"500")
            self.assertEqual(child["conditions"][0]["delay"],"300")
            self.assertEqual(child["filter"],"fade")

    def test_group_coordinates(self):
        pages=self.read("case30.dps")["slides"]
        children=[s for p in pages for s in p["shapes"] if "child_anchor" in s]
        self.assertEqual(len(children),64)
        for s in children:
            self.assertIn("group_id",s)
            self.assertEqual(len(s["page_corners"]),4)
        shapes={s["id"]:s for p in pages for s in p["shapes"]}
        self.assertEqual(shapes[5126]["group_id"],5125)
        for actual,expected in zip(shapes[5126]["page_box"],[731,2814,303,302]):
            self.assertAlmostEqual(actual,expected,places=5)
        self.assertEqual(shapes[23556]["group_id"],23553)
        # 23556 is an empty nested group. The next sibling stays with 23553.
        self.assertFalse(any(s["group_id"]==23556 for s in children))
        self.assertEqual(shapes[23557]["group_id"],23553)
        self.assertAlmostEqual(shapes[23556]["page_box"][0],1014+(1777688-1609518)*5652/8972963)

    def test_table_coordinates(self):
        shapes=self.read("table_test.ppt")["slides"][0]["shapes"]
        index={s["id"]:s for s in shapes}
        self.assertEqual(index[2050]["group_bounds"],[1148,764,6268,2593])
        self.assertEqual(index[2051]["page_box"],[1148,764,1000,234])
        self.assertEqual(index[2052]["page_box"],[2148,764,2413,234])
        self.assertEqual(sum(s.get("group_id")==2050 for s in shapes),29)

        ids = [list(range(i, i+3)) for i in range(2051, 2069, 3)]
        self.assertEqual(index[2050]["table_shape_ids"], ids)
        self.assertEqual(index[2050]["table"], [[index[k].get("text","") for k in row] for row in ids])

    def binary_pivot(self,name):
        doc=self.read(name)
        view,=[t for s in doc["sheets"] for t in s["pivot_tables"]]
        cache,=doc["pivot_caches"].values()
        self.assertNotIn("partial",cache,cache.get("reason"))
        self.assertEqual(view["field_count"],len(view["fields"]))
        self.assertEqual(cache["record_count"],len(cache["records"]))
        return view,cache

    def test_binary_axes(self):
        v,c=self.binary_pivot("pivottable_rowcolpage_field_filter.xls")
        self.assertEqual(v["name"],"PivotTable1")
        self.assertEqual(v["range"],"A4:B6")
        self.assertEqual(v["source"]["sheet"],"Sheet1")
        self.assertEqual(v["source"]["range"],"C1:I4")
        self.assertEqual([v[axis][0]["field"] for axis in ("rows","columns","filters","values")],[0,4,5,1])
        self.assertEqual(v["values"][0]["aggregate"],"sum")
        self.assertEqual(v["fields"][4]["hidden_items"],[2])
        self.assertEqual(v["fields"][5]["hidden_items"],[1])
        self.assertEqual(c["fields"][1]["name"],"Amount")
        self.assertEqual(c["records"][0][2]["value"],"United States")
        self.assertEqual(c["records"][1][3]["value"],"2016-01-07T00:00:00")
        self.assertEqual(c["records"][2][0]["shared_index"],2)

    def test_only_referenced_binary_cache(self):
        v,c=self.binary_pivot("pivottable_bool_field_filter.xls")
        self.assertEqual(v["cache_id"],0)
        self.assertEqual(v["cache_part"],"/_SX_DB_CUR/0003")
        self.assertEqual([x["value"] for x in c["fields"][3]["items"]],[True,False])
        self.assertEqual([r[3]["shared_index"] for r in c["records"]],[0,1,0])

    def test_binary_cache_selection(self):
        doc=self.read("pivot_row_header.xls")
        self.assertEqual(sorted(doc["pivot_caches"]),["/_SX_DB_CUR/0001","/_SX_DB_CUR/0003"])
        tables=[v for s in doc["sheets"] for v in s["pivot_tables"]]
        self.assertEqual(len(tables),2)
        for view in tables:
            cache=doc["pivot_caches"][view["cache_part"]]
            self.assertNotIn("partial",cache,cache.get("reason"))
            self.assertEqual(cache["fields"][view["values"][0]["field"]]["name"],"Amount")

    def test_grouped_cache(self):
        v,c=self.binary_pivot("pivottable_number_grouping.xls")
        self.assertEqual(v["rows"][0]["field"],2)
        self.assertEqual(c["fields"][2]["group_map"],[2,0,1,2])
        self.assertEqual(len(c["records"]),14)
        self.assertEqual(len(c["records"][0]),2)

    def test_binary_missing_and_date_items(self):
        _,c=self.binary_pivot("pivottable_empty_item.xls")
        self.assertIn({"type":"m"},c["fields"][0]["items"])
        _,c=self.binary_pivot("pivottable_date_field_filter.xls")
        self.assertTrue(any(i["type"]=="d" for f in c["fields"] for i in f["items"]))
        v,c=self.binary_pivot("pivot-getpivotdata.xls")
        self.assertEqual(v["source"]["sheet"],"Data")
        self.assertEqual(len(c["records"]),4)

    def test_array_formula_expression(self):
        tab=self.read("inline-array.xls")["sheets"][0]
        groups=tab["formula_groups"]
        self.assertEqual([g["formula"] for g in groups],[
            "={1,2;3,4}","={1,2,3;4,5,6}","={1,2;3,4;5,6}"])
        self.assertEqual(tab["cells"]["B2"]["formula"],groups[0]["formula"])
        self.assertEqual(tab["cells"]["C3"]["formula_anchor"],"B2")
        self.assertEqual(tab["cells"]["C3"]["value"],4)
        self.assertEqual(tab["cells"]["C10"]["formula_anchor"],"B8")

    def test_xml_shared_overlap(self):
        s=self.read("testSharedFormulasSetBlank.xlsx")["sheets"][0]
        self.assertEqual([g["range"] for g in s["formula_groups"]],["A1:A10","A6:A8"])
        cells=s["cells"]
        self.assertEqual(cells["A2"]["formula_info"]["anchor"],"A1")
        self.assertEqual(cells["A3"]["formula_info"]["kind"],"normal")
        self.assertEqual(cells["A7"]["formula_info"]["anchor"],"A6")
        self.assertEqual(cells["A9"]["formula_info"]["anchor"],"A1")
        shifted=self.read("TestShiftRowSharedFormula.xlsx")["sheets"][0]["cells"]
        self.assertEqual(shifted["E5"]["formula_info"]["anchor"],"D5")
        self.assertEqual(shifted["E5"]["formula"],"=SUM(E2:E4)")
        self.assertEqual(shifted["E6"]["formula_info"]["anchor"],"E6")

    def test_custom_sheet_styles(self):
        from tempfile import TemporaryDirectory
        from openpyxl import Workbook
        from openpyxl.styles import Font,PatternFill,Alignment,Border,Side
        with TemporaryDirectory() as tmp:
            book=Workbook()
            tab=book.active
            tab["A1"]=10
            tab["A1"].font=Font(name="等线",bold=True,color="FF112233")
            tab["A1"].fill=PatternFill("solid",fgColor="FF00CCAA")
            tab["A1"].number_format='0.000"元"'
            tab["A1"].alignment=Alignment(horizontal="right")
            tab["B2"].border=Border(left=Side(style="thin",color="FFFF0000"))
            tab.freeze_panes="B2"
            tab.row_dimensions[3].hidden=True
            tab.column_dimensions["C"].width=27
            path=Path(tmp)/"custom.et"
            book.save(path)
            result=self.read(path)
            sheet=result["sheets"][0]
            style=result["styles"][sheet["cells"]["A1"]["style"]]
            font=result["fonts"][int(style["fontId"])]
            self.assertEqual(font["name"]["val"],"等线")
            self.assertEqual(font["color"]["rgb"],"FF112233")
            self.assertIn("b",font)
            self.assertEqual(result["fills"][int(style["fillId"])]["patternFill"]["fgColor"]["rgb"],"FF00CCAA")
            self.assertEqual(result["custom_formats"][style["numFmtId"]],'0.000"元"')
            self.assertEqual(style["alignment"]["horizontal"],"right")
            border=result["styles"][sheet["blank_styles"]["B2"]]["borderId"]
            self.assertEqual(result["borders"][int(border)]["left"]["style"],"thin")
            self.assertTrue(sheet["frozen"])
            self.assertEqual(sheet["pane"]["topLeftCell"],"B2")
            self.assertEqual(sheet["rows"][0]["hidden"],"1")
            self.assertEqual(float(sheet["columns"][0]["width"]),27.0)

    def test_presentation_group_transform(self):
        from tempfile import TemporaryDirectory
        from pptx import Presentation
        with TemporaryDirectory() as tmp:
            deck=Presentation()
            slide=deck.slides.add_slide(deck.slide_layouts[6])
            group=slide.shapes.add_group_shape()
            group.shapes.add_textbox(10,20,100,100).text="左"
            group.shapes.add_textbox(110,120,100,100).text="右"
            group.left,group.top,group.width,group.height=1000,2000,600,400
            group._element.grpSpPr.xfrm.set("flipH","1")
            path=Path(tmp)/"group.pptx"
            deck.save(path)
            shape,=self.read(path)["slides"][0]["shapes"]
            first,second=shape["children"]
            self.assertEqual(first["group_id"],shape["id"])
            self.assertEqual(first["box"],[10,20,100,100])
            self.assertEqual(first["page_box"],[1300,2000,300,200])
            self.assertEqual(second["page_box"],[1000,2200,300,200])
