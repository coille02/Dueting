//! Pinned public Hugging Face snapshots. Weight digests come from LFS,
//! other digests from the Git blobs of these same commits.
use super::{Asset, Decoder, Model};

pub(super) const SMALL: Model = Model {
    decoder: Decoder::Qwen,
    name: "Qwen3-ASR-0.6B",
    label: "Qwen3-ASR 0.6B",
    owner: "Qwen",
    revision: "5eb144179a02acc5e5ba31e748d22b0cf3e303b0",
    files: &[
        Asset {
            name: "preprocessor_config.json",
            bytes: 330,
            sha256: "45e120a4eda2c20c5d7f2ea9354e63536bf35e27aa573fb7cdf78017b378770d",
        },
        Asset {
            name: "config.json",
            bytes: 6193,
            sha256: "76d3ae4601ce939830b2517f4a6cadb86cc51316c3900af6b020b051c21a478c",
        },
        Asset {
            name: "tokenizer_config.json",
            bytes: 12487,
            sha256: "4942d005604266809309cabc9f4e9cb89ce855d59b14681fdc0e1cc62ea26c4c",
        },
        Asset {
            name: "merges.txt",
            bytes: 1671853,
            sha256: "8831e4f1a044471340f7c0a83d7bd71306a5b867e95fd870f74d0c5308a904d5",
        },
        Asset {
            name: "vocab.json",
            bytes: 2776833,
            sha256: "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
        },
        Asset {
            name: "model.safetensors",
            bytes: 1876091704,
            sha256: "79d6cbd4c98c7bbffe9db2edac07f56cd6637d0d5944b27f6c2b8353840323ea",
        },
    ],
};

pub(super) const LARGE: Model = Model {
    decoder: Decoder::Qwen,
    name: "Qwen3-ASR-1.7B",
    label: "Qwen3-ASR 1.7B",
    owner: "Qwen",
    revision: "7278e1e70fe206f11671096ffdd38061171dd6e5",
    files: &[
        Asset {
            name: "preprocessor_config.json",
            bytes: 330,
            sha256: "45e120a4eda2c20c5d7f2ea9354e63536bf35e27aa573fb7cdf78017b378770d",
        },
        Asset {
            name: "config.json",
            bytes: 6194,
            sha256: "2e74a751548b8ad7d7526d29365ad8144c345d8b412b1152d25dc6698452712f",
        },
        Asset {
            name: "tokenizer_config.json",
            bytes: 12487,
            sha256: "4942d005604266809309cabc9f4e9cb89ce855d59b14681fdc0e1cc62ea26c4c",
        },
        Asset {
            name: "model.safetensors.index.json",
            bytes: 64821,
            sha256: "f994739fe38e5210b9e3e8ce6c6307315e2ceac3cb630e7b7414d69dce520f60",
        },
        Asset {
            name: "merges.txt",
            bytes: 1671853,
            sha256: "8831e4f1a044471340f7c0a83d7bd71306a5b867e95fd870f74d0c5308a904d5",
        },
        Asset {
            name: "vocab.json",
            bytes: 2776833,
            sha256: "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
        },
        Asset {
            name: "model-00002-of-00002.safetensors",
            bytes: 478200688,
            sha256: "6e0b9d9e09e2e0238e7ef3cc8a484ab387e91b90f1900bedf88bc92d7929ccfc",
        },
        Asset {
            name: "model-00001-of-00002.safetensors",
            bytes: 4220320824,
            sha256: "a4cd1f1a04d90b757dc7f7dd26254e69a013b19e80efe590a83c6a3bde8608d6",
        },
    ],
};

pub(super) const NANO: Model = Model {
    decoder: Decoder::Cohere,
    name: "cohere-transcribe-2.0-nano",
    label: "Cohere Transcribe 2.0 Nano",
    owner: "CohereLabs",
    revision: "d99838e261282b5198596c33d7a106ca66230ff0",
    files: &[
        Asset {
            name: "processor_config.json",
            bytes: 1187,
            sha256: "c6b8badb39b4621af0348edf9c2fca088ff178d8b6e664933c5023ced493b773",
        },
        Asset {
            name: "config.json",
            bytes: 1936,
            sha256: "257e3681520efc671c34dc065cb04efdb93cb0688ace7654ea2662e5ee506d95",
        },
        Asset {
            name: "alignment_tokenizer/tokenizer.json",
            bytes: 1639617,
            sha256: "f8cc0473d6eddf38289a2084c3a12bbf211911ff95819fe5f3ee43c113bb1587",
        },
        Asset {
            name: "tokenizer.json",
            bytes: 1816684,
            sha256: "e1d0e811976d86979b8d4320d26b52c626b45588b1d9bb39846613bdb054fee5",
        },
        Asset {
            name: "model.safetensors",
            bytes: 912147414,
            sha256: "4b59b6cec716eb988ac7e2e519293d42c5ddd6c615f58914849508f6d2bedc14",
        },
    ],
};

pub(super) const KOASR: Model = Model {
    decoder: Decoder::Cohere,
    name: "koasr-nano-450m",
    label: "KoASR Nano 450M",
    owner: "minpeter",
    revision: "240abb4284e1c9bee8cf8364929459a58eb0d265",
    files: &[
        Asset {
            name: "processor_config.json",
            bytes: 1187,
            sha256: "c6b8badb39b4621af0348edf9c2fca088ff178d8b6e664933c5023ced493b773",
        },
        Asset {
            name: "config.json",
            bytes: 2398,
            sha256: "cccfc47e78729d7486b82bf105b0ed7de5296f9f9845c4cadc33982ff9dbc970",
        },
        Asset {
            name: "alignment_tokenizer/tokenizer.json",
            bytes: 1639617,
            sha256: "f8cc0473d6eddf38289a2084c3a12bbf211911ff95819fe5f3ee43c113bb1587",
        },
        Asset {
            name: "tokenizer.json",
            bytes: 1816684,
            sha256: "e1d0e811976d86979b8d4320d26b52c626b45588b1d9bb39846613bdb054fee5",
        },
        Asset {
            name: "model.safetensors",
            bytes: 938983204,
            sha256: "68f5f7a89aa8fb9c9075014e2d27032c2c989abaafe801183f0fc771eeee7379",
        },
    ],
};

pub(super) const FULL: Model = Model {
    decoder: Decoder::Cohere,
    name: "cohere-transcribe-2.0",
    label: "Cohere Transcribe 2.0",
    owner: "CohereLabs",
    revision: "e7a14c47621a0b2f905fe22e42f601ac0e218201",
    files: &[
        Asset {
            name: "processor_config.json",
            bytes: 1187,
            sha256: "c6b8badb39b4621af0348edf9c2fca088ff178d8b6e664933c5023ced493b773",
        },
        Asset {
            name: "config.json",
            bytes: 1938,
            sha256: "ef82fbeab78cb16d616784ca68a0b718c1fefde75bb22de1703fb7a9fa006a68",
        },
        Asset {
            name: "alignment_tokenizer/tokenizer.json",
            bytes: 1639617,
            sha256: "f8cc0473d6eddf38289a2084c3a12bbf211911ff95819fe5f3ee43c113bb1587",
        },
        Asset {
            name: "tokenizer.json",
            bytes: 1816684,
            sha256: "e1d0e811976d86979b8d4320d26b52c626b45588b1d9bb39846613bdb054fee5",
        },
        Asset {
            name: "model.safetensors",
            bytes: 4294823566,
            sha256: "fa297096a0ca09110b7d21c89a8987ed5e8bfbd377809221dd45f0da11319e30",
        },
    ],
};
