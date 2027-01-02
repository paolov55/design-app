#!/usr/bin/env python3
"""Re-creates assets/photos from Smithsonian Open Access and StockSnap (both CC0).
Needs Pillow.

Usage: python3 tools/fetch_photos.py [name ...]   (run from crates/tandem-templates)
"""
import http.cookiejar, io, re, sys, urllib.parse, urllib.request
from PIL import Image, ImageOps

BASE = "https://smithsonian-open-access.s3-us-west-2.amazonaws.com/media/nzp/"
PHOTOS = {
    # file name            Smithsonian media id
    "cheetah-cub":         "NZP-20140817-6940RG",
    "otter":               "NZP-20070723-148MM",
    "barred-owl":          "NZP-20160416-1109PAJ",
    "red-panda":           "NZP-20191021_047SB",
    "sloth":               "NZP-20200110_005RP",
    "leopard-cub":         "NZP-20190909_0627SP",
}
LONG_SIDE = 2000
# Photos that templates draw tall (Story above all) need more pixels than that,
# or the export check warns that they may look blurry.
LARGER = {
    "cheetah-cub":    3000,
    "fireworks":      1920,
    "pottery-hands":  1440,
    "cafe-counter":   1440,
    "microphone":     1440,
    "kiln-shelves":   1440,
    "mug-shelf":      1440,
    "bud-vases":      1440,
    "bowls":          1440,
    "plate":          1440,
    "blue-wall-door": 1440,
    "antique-coffee": 1440,
    "snowy-spruce":   2400,
}

# file name -> StockSnap page (slug and id), downloaded at 960 px wide, or at full
# size through the page's "Free Download" button for those in LARGER
STOCKSNAP = {
    "pottery-hands":   "art-clay_5AGZX1ZSDQ",
    "daisy-tin":       "flower-bouquet_AMPI6YOIXM",
    "cafe-counter":    "cafe-window_NDIQFBYIHR",
    "microphone":      "microphone-equipment_UOVOJOP3UK",
    "fireworks":       "fireworks-celebration_WLMBCCBJEQ",
    "house-plant":     "house-plant_WB8KRMA9GW",
    "kiln-shelves":    "ceramics-pottery_SWDR6XR7YS",
    "mug-shelf":       "art-craft_FRRB2WV88A",
    "bud-vases":       "jars-blur_JKJS3BCD7N",
    "bowls":           "stacked-bowls_GAMHRIGNDW",
    "plate":           "tomatoes-plate_1ILTCEU3TP",
    "window-tulips":   "flower-vase_UT63XAL8CX",
    "blue-wall-door":  "old-door_GQVQESD35N",
    "antique-coffee":  "antique-coffee_UKPXEXD4TT",
    "snowy-spruce":    "street-lights_XX25WWE1JJ",
}
STOCKSNAP_BASE = "https://cdn.stocksnap.io/img-thumbs/960w/"


AGENT = {"User-Agent": "template-photo-fetch/1.0"}


def full_size(page):
    """The original of a StockSnap photo, as its "Free Download" button gives it."""
    slug, photo_id = page.rsplit("_", 1)
    address = f"https://stocksnap.io/photo/{slug}-{photo_id}"
    opener = urllib.request.build_opener(
        urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
    html = opener.open(urllib.request.Request(address, headers=AGENT), timeout=120).read()
    token = re.search(rb'name="_csrf" value="([^"]+)"', html).group(1)
    form = urllib.parse.urlencode({"_csrf": token, "photoId": photo_id}).encode()
    request = urllib.request.Request(
        "https://stocksnap.io/photo/download", data=form,
        headers={**AGENT, "Referer": address})
    return opener.open(request, timeout=300).read()


def prepare(raw, long_side):
    im = ImageOps.exif_transpose(Image.open(io.BytesIO(raw)))
    icc = im.info.get("icc_profile")
    if icc:
        from PIL import ImageCms
        im = ImageCms.profileToProfile(im, ImageCms.ImageCmsProfile(io.BytesIO(icc)),
                                       ImageCms.createProfile("sRGB"), outputMode="RGB")
    im = im.convert("RGB")
    im.thumbnail((long_side, long_side), Image.LANCZOS)
    return im


def get(url):
    return urllib.request.urlopen(urllib.request.Request(url, headers=AGENT), timeout=120).read()


# Name the photos to fetch only those; none fetches all.
wanted = set(sys.argv[1:])
sources = [(name, BASE + media + ".jpg", None) for name, media in PHOTOS.items()]
sources += [(name, STOCKSNAP_BASE + page + ".jpg", page) for name, page in STOCKSNAP.items()]
for name, url, page in sources:
    if wanted and name not in wanted:
        continue
    raw = full_size(page) if page and name in LARGER else get(url)
    im = prepare(raw, LARGER.get(name, LONG_SIDE))
    im.save(f"assets/photos/{name}.jpg", quality=85)
    print(name, im.size, url)
