"""Do Crowler's own vectors match the reference (Jina's fork of llama.cpp), and does the 4-bit model hold up?
Embeds the same texts, photos and a document page through each setup, then compares them: top-1 on a small
hand-made set, cosine between setups, and speed.
usage: embed_check.py ROOT name=PORT ... name=crowler:model.gguf:vision.gguf:PICTURE_TOKENS ...
A PORT is a running llama-server; crowler: runs the example "dump" of crates/crowler-embed (build it first)."""
import base64, io, json, os, subprocess, sys, tempfile, time, urllib.request
from concurrent.futures import ThreadPoolExecutor
import numpy as np
from PIL import Image, ImageDraw, ImageFont

ROOT = sys.argv[1]
SERVERS = dict(a.split("=", 1) for a in sys.argv[2:])

DOCS = {
 "quote": "Azulejos Prata, quote 0417. 51 hand-painted tiles 20 x 20 cm, cutting and delivery. Total 2,337.00 euros including VAT.",
 "lease": "Residential lease agreement between landlord and tenant. Rent is due on the first of each month, two months' notice to end the lease.",
 "vet": "Vaccination record for Miso, domestic shorthair cat. Rabies booster given on 3 March, next one due in a year.",
 "flight": "Boarding pass. TAP Air Portugal TP 1351, London Heathrow to Lisbon, seat 14C, departs 07:25, terminal 2.",
 "slack1": "Priya: the staging database ran out of connections again, I raised the pool to 40 and restarted the workers.",
 "slack2": "Dana: can someone review the pricing page copy before Thursday? Marketing wants it live for the launch.",
 "recipe": "Red lentil dal: fry cumin and garlic, add lentils, turmeric, tomatoes and stock, simmer 25 minutes, finish with lemon.",
 "tax": "Self assessment tax return 2025/26. Income from self-employment, allowable expenses, payment on account due 31 January.",
 "rust": "fn cosine(a: &[f32], b: &[f32]) -> f32 { a.iter().zip(b).map(|(x, y)| x * y).sum() } // assumes unit vectors",
 "gym": "Your membership renews on 1 February. To cancel, tell us at least 14 days before the renewal date.",
 "wifi": "Router login: open 192.168.1.1 in a browser. The guest network is called Willow-Guest and resets every month.",
 "paper": "We study approximate nearest neighbour search with graph indexes and show how recall falls as the vectors are quantized.",
 "german": "Einladung zur Hauptversammlung der Wohnungseigentümer am 14. Mai, 18 Uhr, im Gemeindesaal.",
 "talk": "Speaker notes: open with the ferry story, then the three numbers, and end on what we ask the board to decide.",
 "car": "Service invoice for the Skoda Octavia: front brake pads and discs replaced, tyres rotated, next service at 90,000 km.",
 "school": "Parents' evening is moved to Wednesday 9 October. Please book a ten minute slot with your child's teacher.",
}
TEXT_Q = {
 "how much do the kitchen tiles cost": "quote", "when can I move out of my flat": "lease", "cat's next shots": "vet",
 "what seat do I have on the plane to Portugal": "flight", "postgres pool exhausted": "slack1", "who needs feedback on website text": "slack2",
 "easy vegetarian dinner with pulses": "recipe", "deadline to pay HMRC": "tax", "dot product function": "rust", "stop my fitness subscription": "gym",
 "guest internet password": "wifi", "HNSW recall with compressed embeddings": "paper", "homeowners meeting date": "german",
 "what to say at the presentation": "talk", "brakes repair bill": "car", "meet the teacher appointment": "school",
}
IMG_Q = {
 "yellow tram on a steep street": "lisbon-4", "blue and white patterned wall tiles": "azulejo-1", "stainless steel fridge and range hood": "kitchen-4",
 "tree silhouette against a purple sunset": "dusk-2", "city lights at night seen from above": "dusk-3", "yellow chair by a window": "kitchen-3",
 "red door beside a park bench": "azulejo-4", "woman waiting for a tram, black and white": "lisbon-2", "small boat on a calm lake": "wallpaper-1",
 "quote with a total for hand-painted tiles": "PAGE", "snowy plain with a mountain": "wallpaper-3", "sun behind a mountain slope": "wallpaper-2",
}

def post(port, prompt, media=None):
    item = {"prompt_string": prompt}
    if media: item["multimodal_data"] = media
    r = urllib.request.Request(f"http://127.0.0.1:{port}/embeddings", json.dumps({"content": [item]}).encode(), {"Content-Type": "application/json"})
    d = json.load(urllib.request.urlopen(r, timeout=60))
    v = np.array(d[0]["embedding"], dtype=np.float32).reshape(-1, 768)[-1]
    return v / np.linalg.norm(v)

def page_png():
    im = Image.new("RGB", (900, 1270), "#fdfcf8"); d = ImageDraw.Draw(im)
    f = lambda s: ImageFont.truetype("/System/Library/Fonts/Supplemental/Georgia.ttf", s)
    d.text((80, 80), "Azulejos Prata", font=f(48), fill="#1f4c8f"); d.text((620, 90), "Quote 0417\n12 November 2026", font=f(24), fill="#222")
    for i, (a, b) in enumerate([("51 hand-painted tiles, 20 x 20 cm", "1,530.00"), ("Cutting and edge trim", "210.00"), ("Delivery and unloading", "160.00"), ("VAT 23%", "437.00"), ("Total", "2,337.00")]):
        d.text((80, 300 + i * 70), a, font=f(28), fill="#222"); d.text((680, 300 + i * 70), "EUR " + b, font=f(28), fill="#222"); d.line((80, 350 + i * 70, 820, 350 + i * 70), fill="#ccc")
    return im

def b64(im):
    im = im.convert("RGB"); im.thumbnail((896, 896)); o = io.BytesIO(); im.save(o, "JPEG", quality=90); return base64.b64encode(o.getvalue()).decode()

names = ["lisbon-1", "lisbon-2", "lisbon-3", "lisbon-4", "azulejo-1", "azulejo-2", "azulejo-3", "azulejo-4", "azulejo-5", "kitchen-1", "kitchen-3", "kitchen-4", "dusk-1", "dusk-2", "dusk-3", "dusk-4", "wallpaper-1", "wallpaper-2", "wallpaper-3", "tiles-1"]
imgs = {n: b64(Image.open(f"{ROOT}/images/{n}.jpg")) for n in names}; imgs["PAGE"] = b64(page_png())

def top1(qs, Q, pool):
    ks = list(pool); M = np.stack([pool[k] for k in ks]); bad = []
    for q, want in qs.items():
        got = ks[int(np.argmax(M @ Q[q]))]
        if got != want: bad.append(f"{q!r} -> {got}, wanted {want}")
    return len(qs) - len(bad), len(qs), bad

def report(name, D, Q, I, speed):
    a, b = top1(TEXT_Q, Q, D), top1(IMG_Q, Q, I)
    out[name] = {**{"d:" + k: v for k, v in D.items()}, **{"q:" + k: v for k, v in Q.items()}, **{"i:" + k: v for k, v in I.items()}}
    print(f"{name:14} text top-1 {a[0]}/{a[1]}  pictures top-1 {b[0]}/{b[1]}  | {speed}", flush=True)
    for x in a[2] + b[2]: print("     miss:", x)

def crowler(name, spec):
    _, model, vision, tokens = spec.split(":")
    with tempfile.TemporaryDirectory() as t:
        pics = {}
        for k, v in imgs.items():
            pics[k] = f"{t}/{k}.jpg"; open(pics[k], "wb").write(base64.b64decode(v))
        texts = {**{"d:" + k: "Document: " + v for k, v in DOCS.items()}, **{"q:" + q: "Query: " + q for qs in (TEXT_Q, IMG_Q) for q in qs}}
        json.dump({"texts": texts, "pictures": {"i:" + k: v for k, v in pics.items()}}, open(f"{t}/in.json", "w"))
        r = subprocess.run([f"{ROOT}/target/release/examples/dump", model, vision, f"{t}/in.json", f"{t}/out.json"], env={**os.environ, "CROWLER_PICTURE_TOKENS": tokens, "CROWLER_BEFORE": "Document: "}, capture_output=True, text=True, timeout=300)
        if r.returncode: sys.exit(f"{name}: {r.stderr[-2000:]}")
        got = {k: np.array(v, dtype=np.float32) for k, v in json.load(open(f"{t}/out.json")).items()}
    part = lambda p: {k[2:]: v for k, v in got.items() if k.startswith(p)}
    report(name, part("d:"), part("q:"), part("i:"), r.stderr.strip().splitlines()[-1])

out = {}
for name, port in SERVERS.items():
    if port.startswith("crowler:"):
        crowler(name, port); continue
    props = json.load(urllib.request.urlopen(f"http://127.0.0.1:{port}/props")); marker = props.get("media_marker") or "<__media__>"
    post(port, "Query: warm up"); post(port, "Document: " + marker, [imgs["PAGE"]])
    t = time.perf_counter(); D = {k: post(port, "Document: " + v) for k, v in DOCS.items()}; td = (time.perf_counter() - t) / len(DOCS)
    lat = []; Q = {}
    for qs in (TEXT_Q, IMG_Q):
        for q in qs: t = time.perf_counter(); Q[q] = post(port, "Query: " + q); lat.append(time.perf_counter() - t)
    t = time.perf_counter(); I = {k: post(port, "Document: " + marker, [v]) for k, v in imgs.items()}; ti = (time.perf_counter() - t) / len(imgs)
    long = "Document: " + " ".join(DOCS.values()) * 1
    t = time.perf_counter()
    with ThreadPoolExecutor(4) as ex: list(ex.map(lambda i: post(port, f"{long} {i}"), range(24)))
    tl = 24 / (time.perf_counter() - t)
    report(name, D, Q, I, f"query {np.median(lat)*1e3:.1f} ms  short text {td*1e3:.1f} ms  picture {ti*1e3:.0f} ms  ~450-token passages {tl:.1f}/s")
base = list(out)[0]
for n in list(out)[1:]:
    for kind, lab in (("q:", "queries"), ("d:", "texts"), ("i:", "pictures")):
        c = [float(out[base][k] @ out[n][k]) for k in out[base] if k.startswith(kind)]
        print(f"cosine {base} vs {n} {lab:9} mean {np.mean(c):.4f}  min {np.min(c):.4f}")
