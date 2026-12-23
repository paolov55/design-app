#!/usr/bin/env python3
"""Re-creates assets/photos from Smithsonian Open Access (CC0). Needs Pillow.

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

for name, media in PHOTOS.items():
    raw = urllib.request.urlopen(BASE + media + ".jpg", timeout=120).read()
    im = ImageOps.exif_transpose(Image.open(io.BytesIO(raw)))
    icc = im.info.get("icc_profile")
    if icc:
        from PIL import ImageCms
        im = ImageCms.profileToProfile(im, ImageCms.ImageCmsProfile(io.BytesIO(icc)),
                                       ImageCms.createProfile("sRGB"), outputMode="RGB")
    im = im.convert("RGB")
    im.thumbnail((LONG_SIDE, LONG_SIDE), Image.LANCZOS)
    im.save(f"assets/photos/{name}.jpg", quality=85)
    print(name, im.size, media)
