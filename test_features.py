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
