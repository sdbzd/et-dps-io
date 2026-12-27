from pathlib import Path
import os
from compare import native
for name in ["FormulaRefs.xls","FormulaSheetRange.xls","FormulaSheetRange.xlsx","3dFormulas.xls","StringFormulas.xls","IfFormulaTest.xls","case20.ett","case25.ett"]:
    d=native(Path(os.environ["NATIVE_EXE"]).resolve(),Path("poi-cases",name))
    for s in d["sheets"]:
        fs=[(a,c.get("formula")) for a,c in s["cells"].items() if c.get("formula")]
        if fs:print("PROBE",name,s["name"],len(fs),str(fs[:5])[:260],str([f for f in fs if '!' in f[1]][:2])[:180])
