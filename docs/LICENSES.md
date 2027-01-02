# Licences of what the app includes or downloads

The licence texts that the installers ship are listed in `packaging/licenses.txt`. Fonts and
template photos are described in `crates/tandem-templates/LICENSES.md`. The libraries built into the app are covered by
`Third-party-licenses.txt`, written while packaging (`packaging/third-party.py`).

## AI models

| Model | Used for | How it reaches people | Licence of the weights |
|---|---|---|---|
| U²-Netp (`crates/subject-model`) | Select Subject, cut-outs, Centre on subject | Inside the app | Apache 2.0 |
| LaMa big-lama, ONNX port by Carve (`crates/inpaint-model`) | Remove object (AI) | Downloaded on first use, not shipped | Apache 2.0 |

Each model's `model/NOTICE` says where its file comes from.

## Open before the app is published

- **LaMa's training photos.** LaMa was trained on the Places2 data set, whose
  [terms](http://places2.csail.mit.edu/download-private.html) limit the photographs to
  non-commercial research and education. The authors publish the weights under Apache 2.0,
  which allows commercial use. Whether the photo terms limit a model trained on them is not
  settled, so the owner of the app should decide before publishing. Removing the `ai-remove`
  feature takes the model out of the app.
- **U²-Netp's training photos.** It was trained on the DUTS data set, whose terms have not
  been checked.
