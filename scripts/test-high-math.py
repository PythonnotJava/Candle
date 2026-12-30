"""Exercise public Panum/High Math contracts across installed Candle backends."""
import argparse
import os
from pathlib import Path
import runpy
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CASES = {"panum_solve": "panum-solve-ok", "high_math_extended": "high-math-extended-ok",
         "high_math_regression": "high-math-regression-ok"}


def test(cc, web, reference):
    env = dict(os.environ, CANDLE_ROOT=str(cc.parent.parent), CANDLE_LIB=str(ROOT / "pkgs"))
    with tempfile.TemporaryDirectory(prefix="Panum tests ") as tmp:
        work = Path(tmp)

        def run(*args):
            p = subprocess.run(args, env=env, cwd=work, capture_output=True, timeout=120,
                               text=True, encoding="utf8", errors="replace")
            if p.returncode:
                raise RuntimeError((args, p.stdout[-500:], p.stderr[-1200:]))
            return p.stdout.strip()

        for name, marker in CASES.items():
            src = ROOT / "examples" / (name + ".candle")
            exe = work / (name + (".exe" if os.name == "nt" else ""))
            run(cc, "build", src, "--release", "-o", exe)
            assert run(exe) == marker
            assert run(cc, "run", src, "--backend", "interpreter") == marker
            print("PASS native + interpreter", name, flush=True)
            if web:
                run(cc, "build", src, "--release", "--target", "web", "--threads", "4", "-o", work / name)
        if web:
            from playwright.sync_api import sync_playwright
            serving = runpy.run_path(str(ROOT / "scripts/test-web.py"))["serving"]
            with sync_playwright() as pw:
                browser = pw.chromium.launch(channel="chrome", headless=True)
                for isolated in [False, True]:
                    with serving(work, isolated) as url:
                        for name, marker in CASES.items():
                            page = browser.new_page()
                            errors = []
                            page.on("pageerror", lambda exc: errors.append(str(exc)))
                            page.goto(f"{url}/{name}/")
                            page.wait_for_function("window.Candle && Candle.exitCode !== null", timeout=20000)
                            data = page.evaluate("[Candle.exitCode,Candle.threads,document.querySelector('#candle-output').textContent.trim()]")
                            assert data == [0, 4 if isolated else 1, marker] and not errors, (name,data,errors)
                            page.close()
                            print("PASS web", name, data[1], "thread(s)", flush=True)
                browser.close()
        if reference:
            from scipy import special
            import math
            src = work / "special_grid.candle"
            src.write_text("""import high_math;
int main(){
    List<double> xs=[0.000001,0.1,0.9,1.0,1.49,1.5,1.999,2.0,2.5,3.0,4.0,8.0,10.0,15.0,19.99,20.0,25.0,50.0,100.0,500.0];
    List<int> orders=[-7,-2,-1,0,1,2,4,9,30,51,100];
    for(int i=0;i<xs.length;i++){
        double x=xs[i];
        for(int j=0;j<orders.length;j++){
            int n=orders[j];
            print(Special.besselJ(n,x));
            print(Special.besselJ(n,-x));
            print(Special.besselY(n,x));
            print(Special.besselI(n,x));
            print(Special.besselI(n,-x));
        }
        print(Special.erf(x));
        print(Special.erfc(x));
    }
    return 0;
}
""", encoding="utf8")
            exe = work / ("grid.exe" if os.name == "nt" else "grid")
            run(cc, "build", src, "--release", "-o", exe)
            actual = iter(map(float, run(exe).split()))
            count = 0
            for x in [1e-6,.1,.9,1.,1.49,1.5,1.999,2.,2.5,3.,4.,8.,10.,15.,19.99,20.,25.,50.,100.,500.]:
                for n in [-7,-2,-1,0,1,2,4,9,30,51,100]:
                    for z in (special.jv(n,x), special.jv(n,-x), special.yv(n,x), special.iv(n,x), special.iv(n,-x)):
                        v = next(actual)
                        assert math.isclose(v,z,abs_tol=1e-13,rel_tol=2e-12), (n,x,v,z)
                        count += 1
                for z in (special.erf(x),special.erfc(x)):
                    v = next(actual)
                    assert math.isclose(v,z,rel_tol=3e-14,abs_tol=1e-300), (x,v,z)
                    count += 1
            assert next(actual,None) is None
            print("PASS",count,"SciPy special-function comparisons")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--compiler",type=Path,default=ROOT/"bin"/("candlec.exe" if os.name == "nt" else "candlec"))
    p.add_argument("--web",action="store_true")
    p.add_argument("--reference",action="store_true")
    args = p.parse_args()
    test(args.compiler.resolve(),args.web,args.reference)
