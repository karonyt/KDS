#!/usr/bin/env python3
"""統合版だけにある翻訳キーの表（data/java/26.3/bedrock_lang.tsv.gz）を作る。

Java の人へ送る文の translate のキーが Java に無いと、キーがそのまま出る（entity.zombie.name・death.attack.sweetBerry など）。
その分だけはサーバーで文字に直して送る（src/java/lang.rs）。

使い方: tools/java-lang.py <BDS の resource_packs/vanilla/texts> [出力（既定 data/java/26.3/bedrock_lang.tsv.gz）]
表: キー \\t 英語 \\t 日本語（ゲームの中で出る系統だけ。画面の設定などは入れない）
"""
import gzip
import json
import sys

KEEP = ('item', 'tile', 'entity', 'commands', 'potion', 'enchantment', 'effect', 'action', 'chat', 'multiplayer', 'death',
        'gameMode', 'itemGroup', 'gui', 'container', 'record', 'sign', 'book', 'attribute', 'biome', 'color', 'raid',
        'tipped_arrow', 'block', 'event', 'trim', 'armor', 'spawn', 'bed', 'respawn', 'portal', 'apocalypse', 'kick',
        'disconnect', 'mob', 'villager', 'tutorial', 'structure_block', 'jigsaw', 'commandBlock', 'selectWorld', 'text', 'title')


def lang(p):
    d = {}
    for line in open(p, encoding='utf-8-sig'):
        line = line.rstrip('\r\n')
        if not line or line.startswith('##') or '=' not in line:
            continue
        k, v = line.split('=', 1)
        d[k.strip()] = v.split('\t#')[0].rstrip()
    return d


def main():
    texts = sys.argv[1]
    en = lang(f'{texts}/en_US.lang')
    ja = lang(f'{texts}/ja_JP.lang')
    # 12/7: 全部のキーを入れる（Java にあるキーでも、引数の "%キー" は文字に直すしかない。
    # 例 %createWorldScreen.gameMode.creative がそのまま出た）。文の言い回しも統合版と同じになる
    rows = [f"{k}\t{en[k]}\t{ja.get(k, '')}" for k in sorted(en)]
    out = sys.argv[2] if len(sys.argv) > 2 else 'data/java/26.3/bedrock_lang.tsv.gz'
    with gzip.open(out, 'wb', 9) as f:
        f.write(('\n'.join(rows) + '\n').encode())
    print(f'{out}: {len(rows)} 件')


if __name__ == '__main__':
    main()
