"""Private coefficient-only diagnostic. No production calls, point samples, or edits."""
from fractions import Fraction as F
from hashlib import sha256
from itertools import product
from math import inf, nextafter
from pathlib import Path
import json

CAPTURE = Path.home() / ".cache/intcad-platform-ci/platform31-curved-records.PUJasb"
STARTS = (0, 2, 4, 6)
Q2, Q4 = (1, 2, 1), (1, 4, 6, 4, 1)


def vec(p):
    return tuple(map(F, p))


def sub(a, b):
    return tuple(x - y for x, y in zip(a, b))


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def det(a, b):
    return a[0] * b[1] - a[1] * b[0]


def cross(a, b):
    return tuple(a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3] for i in range(3))


def l1(a, b):
    return sum(map(abs, sub(a, b)))


def point(h):
    assert h[3] > 0
    return tuple(x / h[3] for x in h[:3])


def stops(k):
    a, b, c, d, e = (k[i] for i in (0, 3, 5, 7, 11))
    assert a < b < c < d < e and k == (a, a, a, b, b, c, c, d, d, e, e, e)
    return a, b, c, d, e


def sense(x):
    assert x
    return 1 if x > 0 else -1


def poly4(term):
    return [sum(Q2[i] * Q2[j] * term(i, j) for i, j in product(range(3), repeat=2) if i + j == k) / Q4[k] for k in range(5)]


def curve_radius(net, centre, radius):
    """One-turn and radial-defect bound about a common planar origin."""
    assert len(net) == 9 and net[0] == net[8]
    radial = [(x - centre[0]*w, y - centre[1]*w) for x, y, _, w in net]
    sign = sense(det(radial[0], radial[1]))
    bound = F(0)
    for i in STARTS:
        p = radial[i:i+3]
        w = [h[3] for h in net[i:i+3]]
        assert min(w) > 0
        assert all(sign*det(p[a], p[b]) > 0 for a, b in ((0, 1), (0, 2), (1, 2)))
        assert all(dot(q, p[1]) > 0 for q in p)
        coeff = poly4(lambda a, b: dot(p[a], p[b]) - radius**2 * w[a] * w[b])
        bound = max(bound, max(map(abs, coeff)) / (min(w)**2 * radius))
    assert bound < radius
    return sign, bound


def wall_rim_bound(wall, wk, physical, ek, uv, interval):
    """Same paired-span quartic residual + continuous Lipschitz warp as rim.rs."""
    wst, est = stops(wk), stops(ek)
    if uv[0] > uv[1]:
        physical, est = physical[::-1], est[::-1]
    residual = rate = F(0)
    for j, i in enumerate(STARTS):
        a, b = wall[i:i+3], physical[i:i+3]
        w, v = min(p[3] for p in a), min(q[3] for q in b)
        residual = max(residual, sum(
            max(map(abs, poly4(lambda s, t: a[s][d]*b[t][3] - b[t][d]*a[s][3]))) / (w*v) for d in range(3)
        ))
        deriv = [2*max(abs(y[d]-x[d]) for x,y in zip(a,a[1:])) / (wst[j+1]-wst[j]) for d in range(4)]
        rate = max(rate, sum(deriv[d]/w + max(abs(x[d]) for x in a)*deriv[3]/w**2 for d in range(3)))
    lo, hi = interval
    shift = max(abs(uv[0] + (u-lo)*(uv[1]-uv[0])/(hi-lo) - v) for u,v in zip(est,wst))
    return residual + rate*shift, shift


def dec(x, toward=inf):
    """The printed decimal itself is directed (not just its binary readback)."""
    f = float(x)
    while (F(repr(f)) < x and toward == inf) or (F(repr(f)) > x and toward == -inf):
        f = nextafter(f, toward)
    return repr(f)


m = json.loads((CAPTURE / "manifest.json").read_bytes())
for name, ref in m["files"].items():
    data = (CAPTURE/name).read_bytes()
    assert (len(data), sha256(data).hexdigest()) == (ref["bytes"], ref["sha256"])
cases = [json.loads((CAPTURE/name).read_bytes()) for name in sorted(m["files"]) if name.endswith(".json")]
assert len(cases) == 2 and cases[0]["tube_record"] == cases[1]["tube_record"]
r = cases[0]["tube_record"]
faces, edges, vertices = (r[k] for k in ("faces", "edges", "vertices"))
assert (len(faces), len(edges), len(vertices)) == (4, 6, 4)
shell, = r["shells"]
assert not shell["wires"] and [p["shells"] for p in r["regions"]] == [[0], [0]]
assert not any(p["void"] for p in r["regions"])
directions = {p["face"]: p["forward"] for p in shell["faces"]}
assert set(directions) == set(range(len(faces)))
for ei, edge in enumerate(edges):
    uses = [(fi, li, pi, not use["forward"]) for fi,f in enumerate(faces)
            for li,loop in enumerate(f["loops"]) for pi,use in enumerate(loop["edges"]) if use["edge"] == ei]
    assert len(uses) == 2 and sorted(uses) == sorted((p["face"],p["loop"],p["position"],p["upper"]) for p in edge["uses"])
walls = sorted((i for i,f in enumerate(faces) if f["surface"]["kind"] == "cylinder"),
               key=lambda i: faces[i]["surface"]["radius"], reverse=True)
assert len(walls) == 2
centre = vec(faces[walls[0]]["surface"]["frame"]["origin"][:2])
print("six manifest files verified; both Tube records identical; selected",
      [(d["selected_face"]["index"], d["selected_face"]["face"]["surface"]["radius"]) for d in cases])
cap_envelopes, cap_ids, collars = {}, {}, []
for rank, wi in enumerate(walls):
    wall = faces[wi]
    radius = F(wall["surface"]["radius"])
    frame = wall["surface"]["frame"]
    fc = vec(frame["origin"][:2])
    net = [[vec(h) for h in row] for row in wall["nurbs"]["homogeneous"]]
    assert len(net) == 9 and all(len(row) == 2 and row[0][:2] == row[1][:2] and row[0][3] == row[1][3] > 0 for row in net)
    assert net[0] == net[-1]
    v0, v1 = vec(wall["domain"][1])
    assert vec(wall["nurbs"]["v_knots"]) == (v0, v0, v1, v1)
    wk = vec(wall["nurbs"]["u_knots"])
    assert (stops(wk)[0],stops(wk)[-1]) == vec(wall["domain"][0])
    (loop,) = wall["loops"]
    uses = loop["edges"]
    assert len(uses) == 4
    seams = [u for u in uses if edges[u["edge"]]["curve"]["kind"] == "line"]
    rims = [u for u in uses if u not in seams]
    assert len(seams) == len(rims) == 2 and seams[0]["edge"] == seams[1]["edge"] and seams[0]["forward"] != seams[1]["forward"]
    oriented = [edges[u["edge"]]["vertices"][::1 if u["forward"] else -1] for u in uses]
    assert all(oriented[i][1] == oriented[(i+1)%4][0] for i in range(4))
    sid = seams[0]["edge"]
    seam = edges[sid]
    a, b = [vec(seam["curve"][k]) for k in ("start", "end")]
    assert a[:2] == b[:2] and b[2] > a[2]
    interval = vec(seam["interval"])
    line = [tuple(x+(y-x)*t for x,y in zip(a,b)) for t in interval]
    assert interval[0] < interval[1]
    assert {F(su["pcurve"]["points"][0][0]) for su in seams} == {wk[0],wk[-1]}
    for su in seams:
        p, q = [vec(p) for p in su["pcurve"]["points"]]
        assert p[0] == q[0] and v0 <= p[1] < q[1] <= v1
        lo, hi = interval
        assert vec(su["pcurve"]["knots"]) == (lo,lo,hi,hi)
    ends = [[row[e] for row in net] for e in (0,1)]
    ws, wrad = curve_radius(ends[0], centre, radius)
    zup = all(q[2] > p[2] for p,q in net)
    assert zup or all(q[2] < p[2] for p,q in net)
    assert ((ws > 0) == zup) == (directions[wi] != bool(rank))
    lx, ly = (vec(frame[d][:2]) for d in ("x_axis", "y_axis"))
    _, label_defect = curve_radius(ends[0], fc, radius)
    label_drift = max(abs(dot(lx,lx)-1),abs(dot(ly,ly)-1)) + abs(dot(lx,ly))
    assert label_drift < 1
    print(f"wall F{wi}: radius={radius}, common-centre defect<={dec(wrad)}; raw angular sign={ws}; axial increases={zup}")
    for use in rims:
        eid = use["edge"]
        edge = edges[eid]
        assert len(edge["uses"]) == 2
        link, = [x for x in edge["uses"] if x["face"] != wi]
        ci, li = link["face"], link["loop"]
        assert li == rank and link["position"] == 0 and edge["vertices"][0] == edge["vertices"][1]
        cap = faces[ci]
        assert cap["surface"]["kind"] == "plane" and "nurbs" not in cap and len(cap["loops"]) == 2
        cu, = cap["loops"][li]["edges"]
        assert cu["edge"] == eid and cu["forward"] != link["upper"]
        assert (cu["forward"] == directions[ci]) != (use["forward"] == directions[wi])
        uv = [vec(p) for p in use["pcurve"]["points"]]
        assert uv[0][1] == uv[1][1] and set((uv[0][0], uv[1][0])) == set((wk[0], wk[-1]))
        lo, hi = vec(edge["interval"])
        assert vec(use["pcurve"]["knots"]) == (lo,lo,hi,hi)
        end = (v0, v1).index(uv[0][1])
        level = "bottom" if (end == 0) == zup else "top"
        assert cap_ids.setdefault(level,ci) == ci
        s = cap["surface"]
        o,u,v = (vec(s[k]) for k in ("origin", "u_axis", "v_axis"))
        n = cross(u,v)
        assert sense(n[2] if directions[ci] else -n[2]) == (1 if level == "top" else -1)
        physical = [vec(h) for h in edge["nurbs"]["homogeneous"]]
        cpc = [vec(h) for h in cu["pcurve"]["homogeneous"]]
        ek = vec(edge["nurbs"]["knots"])
        assert vec(cu["pcurve"]["knots"]) == ek and (stops(ek)[0], stops(ek)[-1]) == vec(edge["interval"])
        assert len(cpc) == len(physical) == 9 and [h[2] for h in cpc] == [h[3] for h in physical]
        assert all(all(F(domain[0]) <= p[i]/p[2] <= F(domain[1]) for i,domain in enumerate(cap["domain"])) for p in cpc)
        cp = [tuple(o[d]*w + u[d]*a + v[d]*b for d in range(3)) + (w,) for a,b,w in cpc]
        cs, crad = curve_radius(cp, centre, radius)
        assert cs * sense(n[2]) * (1 if cu["forward"] else -1) == (1 if rank == 0 else -1)
        _, erad = curve_radius(physical, centre, radius)
        ew, shift = wall_rim_bound(ends[end], wk, physical, ek, [p[0] for p in uv], vec(edge["interval"]))
        ec = max(l1(point(p),point(q)) for p,q in zip(cp,physical))
        nz = abs(n[2])
        want = -1 if directions[ci] else 1
        aval = [dot(n,sub(p[:3], tuple(x*p[3] for x in o))) for p in ends[end]]
        denom = [want*dot(n,sub(q[:3],p[:3])) for p,q in zip(ends[end],ends[1-end])]
        assert all(d > 0 for d in denom)
        weight = [p[3] for p in ends[end]]
        delta = [abs(x)/(w*nz) for x,w in zip(aval,weight)]
        parameter = max(abs(x)/d for x,d in zip(aval,denom))
        side_lower = min(d/w for d,w in zip(denom,weight))
        radial_join = (F(2)+(abs(n[0])+abs(n[1]))/nz)*(wrad+crad)
        vi = edge["vertices"][0]
        tip = seam["vertices"].index(vi)
        assert tip == end
        x = vec(vertices[vi]["point"])
        w0,w1 = [point(e[0]) for e in ends]
        gap = F(0)
        for su in seams:
            pts = [vec(p) for p in su["pcurve"]["points"]]
            for k,t in enumerate(pts):
                fraction = (t[1]-v0)/(v1-v0)
                q = tuple(a+(b-a)*fraction for a,b in zip(w0,w1))
                gap = max(gap,l1(q,line[k]))
        sj = gap + sum(l1(q,x) for q in [line[tip],point(ends[end][0]),point(physical[0]),point(cp[0])]) + label_defect + radius*label_drift
        seam_cross = abs(dot(n,sub(line[tip],o)))/nz
        collar = ew + ec + sj + max(max(delta),seam_cross) + radial_join
        budget = min(F(p["tolerance"]) for p in (r,edge,seam,vertices[vi]))
        assert collar < budget
        conditioning = nz / sum(map(abs,n))
        print(f"  {level} F{ci}/E{eid}: inward slope>={dec(side_lower,-inf)}, transversality>={dec(conditioning,-inf)}, per-cell axial upper={[dec(max(delta[i:i+3])) for i in STARTS]}")
        print(f"    s-shift<={dec(parameter)}, plane/physical-seam shift<={dec(seam_cross)}, wall/rim<={dec(ew)} (knot shift {dec(shift)}), cap/rim<={dec(ec)}")
        print(f"    seam/vertex<={dec(sj)}, same-ray join<={dec(radial_join)}, composed collar<={dec(collar)}, budget>={dec(budget,-inf)}")
        altitude = [o[2]+u[2]*F(a)+v[2]*F(b) for a,b in product(*cap["domain"])]
        cap_envelopes[level] = min(altitude),max(altitude)
        z = [point(h)[2] for h in physical]
        radial = max(wrad,crad,erad) + collar
        # Include the full physical seam in the wall's radial strip, via the
        # uniform lift-to-seam bound. Its wall seam lift has wall radius.
        radial = max(radial, wrad + gap)
        collars.append((rank,level,(radius-radial,radius+radial),(min(z)-collar,max(z)+collar)))

radial_gap = min(rad[0] for rank,_,rad,_ in collars if rank == 0) - max(rad[1] for rank,_,rad,_ in collars if rank == 1)
axial_gap = min([cap_envelopes["top"][0]]+[z[0] for _,end,_,z in collars if end == "top"]) \
           - max([cap_envelopes["bottom"][1]]+[z[1] for _,end,_,z in collars if end == "bottom"])
assert len(set(cap_ids.values())) == 2 and radial_gap > 0 and axial_gap > 0
print("separation of entire radial strips >=",dec(radial_gap,-inf))
print("opposite cap and collar altitude separation >=",dec(axial_gap,-inf))
