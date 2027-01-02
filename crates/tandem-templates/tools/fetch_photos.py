#!/usr/bin/env python3
"""Re-creates assets/photos from Smithsonian Open Access and StockSnap (both CC0).
Needs Pillow.

Usage: python3 tools/fetch_photos.py   (run from crates/tandem-templates)
"""
import io, sys, urllib.request
from PIL import Image, ImageOps

BASE = "https://smithsonian-open-access.s3-us-west-2.amazonaws.com/media/nzp/"
PHOTOS = {
    # file name            Smithsonian media id
    "cheetah-cub":         "NZP-20140817-6940RG",
    "otter":               "NZP-20070723-148MM",
    "barred-owl":          "NZP-20160416-1109PAJ",
    "flamingos-snow":      "NZP-20090127-0422MM-000002",
    "red-panda":           "NZP-20191021_047SB",
    "sloth":               "NZP-20200110_005RP",
    "leopard-cub":         "NZP-20190909_0627SP",
}
LONG_SIDE = 2000

# file name -> StockSnap page (slug and id), downloaded at 960 px wide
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
}
STOCKSNAP_BASE = "https://cdn.stocksnap.io/img-thumbs/960w/"


def fetch(url):
    request = urllib.request.Request(url, headers={"User-Agent": "template-photo-fetch/1.0"})
    raw = urllib.request.urlopen(request, timeout=120).read()
    im = ImageOps.exif_transpose(Image.open(io.BytesIO(raw)))
    icc = im.info.get("icc_profile")
    if icc:
        from PIL import ImageCms
        im = ImageCms.profileToProfile(im, ImageCms.ImageCmsProfile(io.BytesIO(icc)),
                                       ImageCms.createProfile("sRGB"), outputMode="RGB")
    im = im.convert("RGB")
    im.thumbnail((LONG_SIDE, LONG_SIDE), Image.LANCZOS)
    return im


sources = [(name, BASE + media + ".jpg") for name, media in PHOTOS.items()]
sources += [(name, STOCKSNAP_BASE + page + ".jpg") for name, page in STOCKSNAP.items()]
for name, url in sources:
    im = fetch(url)
    im.save(f"assets/photos/{name}.jpg", quality=85)
    print(name, im.size, url)
