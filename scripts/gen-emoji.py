#!/usr/bin/env python3
"""Generate apps/rainshadow-desktop/src/lib/emoji.data.json: the emoji the composer and the
reaction picker suggest when you type `:name`.

Names come from the Unicode Character Database that ships with Python (`unicodedata`), as
`snake_case` slugs, so every single-code-point emoji in the main emoji blocks is findable by
its official name ("face with tears of joy"). ALIASES adds the short names people actually
type (`joy`, `+1`, `tada`, `fire`), after the GitHub/Slack shortcodes, and a few sequences
(flags, ZWJ) that have no single code point.

Run it with the Python the machine has (3.12+ gives Unicode 15+); commit the output.

    python3 scripts/gen-emoji.py
"""

from __future__ import annotations

import json
import re
import sys
import unicodedata
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent / "apps/rainshadow-desktop/src/lib/emoji.data.json"

# Code point ranges that are emoji blocks. Unassigned points raise in `unicodedata.name`
# and are skipped; skin-tone modifiers and regional indicators are skipped explicitly.
RANGES = [
    (0x1F300, 0x1F5FF),  # Miscellaneous Symbols and Pictographs
    (0x1F600, 0x1F64F),  # Emoticons
    (0x1F680, 0x1F6FF),  # Transport and Map Symbols
    (0x1F900, 0x1F9FF),  # Supplemental Symbols and Pictographs
    (0x1F7E0, 0x1F7EB),  # Geometric Shapes Extended (coloured circles and squares)
    (0x1FA70, 0x1FAFF),  # Symbols and Pictographs Extended-A
]
SKIP = set(range(0x1F3FB, 0x1F400)) | set(range(0x1F1E6, 0x1F200))

# Text-default code points in the ranges above: they need U+FE0F to render as emoji.
TEXT_DEFAULT = (
    [0x1F321, *range(0x1F324, 0x1F32D), 0x1F336, 0x1F37D, 0x1F396, 0x1F397, *range(0x1F399, 0x1F39C), 0x1F39E, 0x1F39F]
    + [*range(0x1F3CB, 0x1F3CF), *range(0x1F3D4, 0x1F3E0), 0x1F3F3, 0x1F3F5, 0x1F3F7, 0x1F43F, 0x1F441, 0x1F4FD]
    + [0x1F549, 0x1F54A, 0x1F56F, 0x1F570, *range(0x1F573, 0x1F57A), 0x1F587, *range(0x1F58A, 0x1F58E), 0x1F590]
    + [0x1F5A5, 0x1F5A8, 0x1F5B1, 0x1F5B2, 0x1F5BC, *range(0x1F5C2, 0x1F5C5), *range(0x1F5D1, 0x1F5D4)]
    + [*range(0x1F5DC, 0x1F5DF), 0x1F5E1, 0x1F5E3, 0x1F5E8, 0x1F5EF, 0x1F5F3, 0x1F5FA, 0x1F6CB, *range(0x1F6CD, 0x1F6D0)]
    + [*range(0x1F6E0, 0x1F6E6), 0x1F6E9, 0x1F6F0, 0x1F6F3]
)

# Emoji outside those blocks (older symbols): (code point, needs VS16).
EXTRA = [
    (0x00A9, True), (0x00AE, True), (0x203C, True), (0x2049, True), (0x2122, True), (0x2139, True),
    *((cp, True) for cp in range(0x2194, 0x219A)), (0x21A9, True), (0x21AA, True), (0x231A, False), (0x231B, False),
    (0x2328, True), (0x23CF, True), *((cp, False) for cp in range(0x23E9, 0x23ED)), (0x23ED, True), (0x23EE, True),
    (0x23EF, True), (0x23F0, False), (0x23F1, True), (0x23F2, True), (0x23F3, False), (0x23F8, True), (0x23F9, True),
    (0x23FA, True), (0x24C2, True), (0x25AA, True), (0x25AB, True), (0x25B6, True), (0x25C0, True),
    *((cp, True) for cp in range(0x25FB, 0x25FD)), (0x25FD, False), (0x25FE, False),
    (0x2600, True), (0x2601, True), (0x2602, True), (0x2603, True), (0x2604, True), (0x260E, True), (0x2611, True),
    (0x2614, False), (0x2615, False), (0x2618, True), (0x261D, True), (0x2620, True), (0x2622, True), (0x2623, True),
    (0x2626, True), (0x262A, True), (0x262E, True), (0x262F, True), *((cp, True) for cp in range(0x2638, 0x263B)),
    (0x2640, True), (0x2642, True), *((cp, False) for cp in range(0x2648, 0x2654)), (0x265F, True), (0x2660, True),
    (0x2663, True), (0x2665, True), (0x2666, True), (0x2668, True), (0x267B, True), (0x267E, True), (0x267F, False),
    (0x2692, True), (0x2693, False), (0x2694, True), (0x2695, True), (0x2696, True), (0x2697, True), (0x2699, True),
    (0x269B, True), (0x269C, True), (0x26A0, True), (0x26A1, False), (0x26A7, True), (0x26AA, False), (0x26AB, False),
    (0x26B0, True), (0x26B1, True), (0x26BD, False), (0x26BE, False), (0x26C4, False), (0x26C5, False), (0x26C8, True),
    (0x26CE, False), (0x26CF, True), (0x26D1, True), (0x26D3, True), (0x26D4, False), (0x26E9, True), (0x26EA, False),
    (0x26F0, True), (0x26F1, True), (0x26F2, False), (0x26F3, False), (0x26F4, True), (0x26F5, False), (0x26F7, True),
    (0x26F8, True), (0x26F9, True), (0x26FA, False), (0x26FD, False), (0x2702, True), (0x2705, False), (0x2708, True),
    (0x2709, True), (0x270A, False), (0x270B, False), (0x270C, True), (0x270D, True), (0x270F, True), (0x2712, True),
    (0x2714, True), (0x2716, True), (0x271D, True), (0x2721, True), (0x2728, False), (0x2733, True), (0x2734, True),
    (0x2744, True), (0x2747, True), (0x274C, False), (0x274E, False), *((cp, False) for cp in range(0x2753, 0x2756)),
    (0x2757, False), (0x2763, True), (0x2764, True), (0x2795, False), (0x2796, False), (0x2797, False), (0x27A1, True),
    (0x27B0, False), (0x27BF, False), (0x2934, True), (0x2935, True), *((cp, True) for cp in range(0x2B05, 0x2B08)),
    (0x2B1B, False), (0x2B1C, False), (0x2B50, False), (0x2B55, False), (0x3030, True), (0x303D, True), (0x3297, True),
    (0x3299, True), (0x1F004, False), (0x1F0CF, False), (0x1F170, True), (0x1F171, True), (0x1F17E, True), (0x1F17F, True),
    (0x1F18E, False), *((cp, False) for cp in range(0x1F191, 0x1F19B)), (0x1F201, False), (0x1F202, True), (0x1F21A, False),
    (0x1F22F, False), *((cp, False) for cp in range(0x1F232, 0x1F237)), (0x1F237, True), (0x1F238, False), (0x1F239, False),
    (0x1F23A, False), (0x1F250, False), (0x1F251, False),
]

# Sequences with no single code point: glyph -> names.
SEQUENCES = {
    "\U0001F3F3️‍\U0001F308": ["rainbow_flag", "pride_flag"],
    "\U0001F3F3️‍⚧️": ["transgender_flag"],
    "\U0001F3F4‍☠️": ["pirate_flag"],
    "\U0001F937‍♀️": ["woman_shrugging"],
    "\U0001F937‍♂️": ["man_shrugging"],
    "\U0001F926‍♀️": ["woman_facepalming"],
    "\U0001F926‍♂️": ["man_facepalming"],
    "\U0001F9D1‍\U0001F4BB": ["technologist"],
    "\U0001F9D1‍\U0001F52C": ["scientist"],
    "\U0001F9D1‍\U0001F373": ["cook"],
    "\U0001F9D1‍\U0001F3A8": ["artist"],
    "\U0001F468‍\U0001F469‍\U0001F467": ["family_man_woman_girl"],
    "\U0001F469‍\U0001F469‍\U0001F466": ["family_woman_woman_boy"],
    "\U0001F468‍\U0001F468‍\U0001F466": ["family_man_man_boy"],
    "\U0001F441️‍\U0001F5E8️": ["eye_speech_bubble"],
    "\U0001F43B‍❄️": ["polar_bear"],
    "\U0001F415‍\U0001F9BA": ["service_dog"],
    "\U0001F408‍⬛": ["black_cat"],
    "\U0001F426‍⬛": ["black_bird"],
    "❤️‍\U0001F525": ["heart_on_fire"],
    "❤️‍\U0001FA79": ["mending_heart"],
    "\U0001F636‍\U0001F32B️": ["face_in_clouds"],
    "\U0001F62E‍\U0001F4A8": ["face_exhaling"],
    "\U0001F635‍\U0001F4AB": ["face_with_spiral_eyes"],
    "\U0001F1E8\U0001F1E6": ["flag_canada", "canada"],
    "\U0001F1FA\U0001F1F8": ["flag_united_states", "us", "usa"],
    "\U0001F1EC\U0001F1E7": ["flag_united_kingdom", "uk", "gb"],
    "\U0001F1EB\U0001F1F7": ["flag_france", "fr"],
    "\U0001F1E9\U0001F1EA": ["flag_germany", "de"],
    "\U0001F1EF\U0001F1F5": ["flag_japan", "jp"],
    "\U0001F1E6\U0001F1FA": ["flag_australia", "au"],
    "\U0001F1EA\U0001F1FA": ["flag_european_union", "eu"],
    "\U0001F1FA\U0001F1E6": ["flag_ukraine", "ua"],
    "\U0001F1F3\U0001F1F1": ["flag_netherlands", "nl"],
    "\U0001F1F8\U0001F1EA": ["flag_sweden", "se"],
    "\U0001F1F3\U0001F1F4": ["flag_norway", "no"],
    "\U0001F1EE\U0001F1F9": ["flag_italy", "it"],
    "\U0001F1EA\U0001F1F8": ["flag_spain", "es"],
    "\U0001F1F2\U0001F1FD": ["flag_mexico", "mx"],
    "\U0001F1E7\U0001F1F7": ["flag_brazil", "br"],
    "\U0001F1EE\U0001F1F3": ["flag_india", "in"],
    "\U0001F1F0\U0001F1F7": ["flag_south_korea", "kr"],
    "\U0001F1E8\U0001F1F3": ["flag_china", "cn"],
    "\U0001F1F3\U0001F1FF": ["flag_new_zealand", "nz"],
    "\U0001F1EE\U0001F1EA": ["flag_ireland", "ie"],
}

# The short names people type (GitHub/Slack shortcodes first). Keyed by the glyph without
# any U+FE0F so they attach whichever form the generator produced.
ALIASES: dict[str, list[str]] = {
    "😀": ["grinning"], "😃": ["smiley"], "😄": ["smile"], "😁": ["grin"], "😆": ["laughing", "satisfied"],
    "😅": ["sweat_smile"], "🤣": ["rofl"], "😂": ["joy"], "🙂": ["slightly_smiling_face", "slight_smile"],
    "🙃": ["upside_down_face"], "😉": ["wink"], "😊": ["blush"], "😇": ["innocent"], "🥰": ["smiling_face_with_three_hearts"],
    "😍": ["heart_eyes"], "🤩": ["star_struck"], "😘": ["kissing_heart"], "😗": ["kissing"], "☺": ["relaxed"],
    "😚": ["kissing_closed_eyes"], "😙": ["kissing_smiling_eyes"], "😋": ["yum"], "😛": ["stuck_out_tongue"],
    "😜": ["stuck_out_tongue_winking_eye"], "🤪": ["zany_face"], "😝": ["stuck_out_tongue_closed_eyes"],
    "🤑": ["money_mouth_face"], "🤗": ["hugs", "hugging_face"], "🤭": ["hand_over_mouth"], "🤫": ["shushing_face"],
    "🤔": ["thinking"], "🤐": ["zipper_mouth_face"], "🤨": ["raised_eyebrow"], "😐": ["neutral_face"],
    "😑": ["expressionless"], "😶": ["no_mouth"], "😏": ["smirk"], "😒": ["unamused"], "🙄": ["roll_eyes", "eyeroll"],
    "😬": ["grimacing"], "🤥": ["lying_face"], "😌": ["relieved"], "😔": ["pensive"], "😪": ["sleepy"],
    "🤤": ["drooling_face"], "😴": ["sleeping"], "😷": ["mask"], "🤒": ["face_with_thermometer"],
    "🤕": ["face_with_head_bandage"], "🤢": ["nauseated_face"], "🤮": ["vomiting_face"], "🤧": ["sneezing_face"],
    "🥵": ["hot_face"], "🥶": ["cold_face"], "🥴": ["woozy_face"], "😵": ["dizzy_face"], "🤯": ["exploding_head"],
    "🤠": ["cowboy_hat_face"], "🥳": ["partying_face", "party"], "🥸": ["disguised_face"], "😎": ["sunglasses", "cool"],
    "🤓": ["nerd_face"], "🧐": ["monocle_face"], "😕": ["confused"], "😟": ["worried"], "🙁": ["slightly_frowning_face"],
    "☹": ["frowning_face"], "😮": ["open_mouth"], "😯": ["hushed"], "😲": ["astonished"], "😳": ["flushed"],
    "🥺": ["pleading_face"], "😦": ["frowning"], "😧": ["anguished"], "😨": ["fearful"], "😰": ["cold_sweat"],
    "😥": ["disappointed_relieved"], "😢": ["cry"], "😭": ["sob"], "😱": ["scream"], "😖": ["confounded"],
    "😣": ["persevere"], "😞": ["disappointed"], "😓": ["sweat"], "😩": ["weary"], "😫": ["tired_face"],
    "🥱": ["yawning_face"], "😤": ["triumph"], "😡": ["rage", "pout"], "😠": ["angry"], "🤬": ["cursing_face"],
    "😈": ["smiling_imp"], "👿": ["imp"], "💀": ["skull"], "☠": ["skull_and_crossbones"], "💩": ["poop", "hankey", "shit"],
    "🤡": ["clown_face"], "👹": ["japanese_ogre"], "👺": ["japanese_goblin"], "👻": ["ghost"], "👽": ["alien"],
    "👾": ["space_invader"], "🤖": ["robot"], "😺": ["smiley_cat"], "😸": ["smile_cat"], "😹": ["joy_cat"],
    "😻": ["heart_eyes_cat"], "😼": ["smirk_cat"], "😽": ["kissing_cat"], "🙀": ["scream_cat"], "😿": ["crying_cat_face"],
    "😾": ["pouting_cat"], "🙈": ["see_no_evil"], "🙉": ["hear_no_evil"], "🙊": ["speak_no_evil"],
    "💋": ["kiss"], "💌": ["love_letter"], "💘": ["cupid"], "💝": ["gift_heart"], "💖": ["sparkling_heart"],
    "💗": ["heartpulse"], "💓": ["heartbeat"], "💞": ["revolving_hearts"], "💕": ["two_hearts"], "💟": ["heart_decoration"],
    "❣": ["heavy_heart_exclamation"], "💔": ["broken_heart"], "❤": ["heart", "red_heart"], "🧡": ["orange_heart"],
    "💛": ["yellow_heart"], "💚": ["green_heart"], "💙": ["blue_heart"], "💜": ["purple_heart"], "🤎": ["brown_heart"],
    "🖤": ["black_heart"], "🤍": ["white_heart"], "💯": ["100"], "💢": ["anger"], "💥": ["boom", "collision"],
    "💫": ["dizzy"], "💦": ["sweat_drops"], "💨": ["dash"], "🕳": ["hole"], "💣": ["bomb"], "💬": ["speech_balloon"],
    "👁": ["eye"], "🗨": ["left_speech_bubble"], "🗯": ["right_anger_bubble"], "💭": ["thought_balloon"], "💤": ["zzz"],
    "👋": ["wave", "hand_wave"], "🤚": ["raised_back_of_hand"], "🖐": ["raised_hand_with_fingers_splayed"],
    "✋": ["hand", "raised_hand"], "🖖": ["vulcan_salute"], "👌": ["ok_hand"], "🤌": ["pinched_fingers"],
    "🤏": ["pinching_hand"], "✌": ["v", "victory"], "🤞": ["crossed_fingers", "fingers_crossed"], "🤟": ["love_you_gesture"],
    "🤘": ["metal"], "🤙": ["call_me_hand"], "👈": ["point_left"], "👉": ["point_right"], "👆": ["point_up_2"],
    "🖕": ["middle_finger", "fu"], "👇": ["point_down"], "☝": ["point_up"], "👍": ["+1", "thumbsup", "thumbs_up"],
    "👎": ["-1", "thumbsdown", "thumbs_down"], "✊": ["fist", "fist_raised"], "👊": ["punch", "facepunch"],
    "🤛": ["fist_left"], "🤜": ["fist_right"], "👏": ["clap"], "🙌": ["raised_hands"], "👐": ["open_hands"],
    "🤲": ["palms_up_together"], "🤝": ["handshake"], "🙏": ["pray"], "✍": ["writing_hand"], "💅": ["nail_care"],
    "🤳": ["selfie"], "💪": ["muscle"], "🦾": ["mechanical_arm"], "🦿": ["mechanical_leg"], "🦵": ["leg"], "🦶": ["foot"],
    "👂": ["ear"], "🦻": ["ear_with_hearing_aid"], "👃": ["nose"], "🧠": ["brain"], "🫀": ["anatomical_heart"],
    "🫁": ["lungs"], "🦷": ["tooth"], "🦴": ["bone"], "👀": ["eyes"], "👅": ["tongue"], "👄": ["lips"],
    "👶": ["baby"], "🧒": ["child"], "👦": ["boy"], "👧": ["girl"], "🧑": ["adult"], "👱": ["blond_haired_person"],
    "👨": ["man"], "🧔": ["bearded_person"], "👩": ["woman"], "🧓": ["older_adult"], "👴": ["older_man"],
    "👵": ["older_woman"], "🙍": ["frowning_person"], "🙎": ["pouting_face"], "🙅": ["no_good"], "🙆": ["ok_person"],
    "💁": ["tipping_hand_person", "information_desk_person"], "🙋": ["raising_hand"], "🧏": ["deaf_person"],
    "🙇": ["bow"], "🤦": ["facepalm"], "🤷": ["shrug"], "👮": ["police_officer", "cop"], "🕵": ["detective"],
    "💂": ["guard"], "🥷": ["ninja"], "👷": ["construction_worker"], "🤴": ["prince"], "👸": ["princess"],
    "👳": ["person_with_turban"], "👲": ["man_with_gua_pi_mao"], "🧕": ["woman_with_headscarf"], "🤵": ["person_in_tuxedo"],
    "👰": ["person_with_veil", "bride_with_veil"], "🤰": ["pregnant_woman"], "🤱": ["breast_feeding"], "👼": ["angel"],
    "🎅": ["santa"], "🤶": ["mrs_claus"], "🦸": ["superhero"], "🦹": ["supervillain"], "🧙": ["mage"], "🧚": ["fairy"],
    "🧛": ["vampire"], "🧜": ["merperson"], "🧝": ["elf"], "🧞": ["genie"], "🧟": ["zombie"], "💆": ["massage"],
    "💇": ["haircut"], "🚶": ["walking"], "🧍": ["standing_person"], "🧎": ["kneeling_person"], "🏃": ["runner", "running"],
    "💃": ["dancer"], "🕺": ["man_dancing"], "🕴": ["business_suit_levitating"], "👯": ["dancers"], "🧖": ["sauna_person"],
    "🧗": ["climbing"], "🤺": ["person_fencing"], "🏇": ["horse_racing"], "⛷": ["skier"], "🏂": ["snowboarder"],
    "🏌": ["golfing"], "🏄": ["surfer"], "🚣": ["rowboat"], "🏊": ["swimmer"], "⛹": ["bouncing_ball_person"],
    "🏋": ["weight_lifting"], "🚴": ["bicyclist"], "🚵": ["mountain_bicyclist"], "🤸": ["cartwheeling"],
    "🤼": ["wrestling"], "🤽": ["water_polo"], "🤾": ["handball_person"], "🤹": ["juggling_person"], "🧘": ["lotus_position"],
    "🛀": ["bath"], "🛌": ["sleeping_bed"], "👭": ["two_women_holding_hands"], "👫": ["couple"],
    "👬": ["two_men_holding_hands"], "💏": ["couplekiss"], "💑": ["couple_with_heart"], "👪": ["family"],
    "🗣": ["speaking_head"], "👤": ["bust_in_silhouette"], "👥": ["busts_in_silhouette"], "🫂": ["people_hugging"],
    "👣": ["footprints"],
    "🐵": ["monkey_face"], "🐒": ["monkey"], "🦍": ["gorilla"], "🦧": ["orangutan"], "🐶": ["dog"], "🐕": ["dog2"],
    "🦮": ["guide_dog"], "🐩": ["poodle"], "🐺": ["wolf"], "🦊": ["fox_face"], "🦝": ["raccoon"], "🐱": ["cat"],
    "🐈": ["cat2"], "🦁": ["lion"], "🐯": ["tiger"], "🐅": ["tiger2"], "🐆": ["leopard"], "🐴": ["horse"],
    "🐎": ["racehorse"], "🦄": ["unicorn"], "🦓": ["zebra"], "🦌": ["deer"], "🦬": ["bison"], "🐮": ["cow"], "🐂": ["ox"],
    "🐃": ["water_buffalo"], "🐄": ["cow2"], "🐷": ["pig"], "🐖": ["pig2"], "🐗": ["boar"], "🐽": ["pig_nose"],
    "🐏": ["ram"], "🐑": ["sheep"], "🐐": ["goat"], "🐪": ["dromedary_camel"], "🐫": ["camel"], "🦙": ["llama"],
    "🦒": ["giraffe"], "🐘": ["elephant"], "🦣": ["mammoth"], "🦏": ["rhinoceros"], "🦛": ["hippopotamus"],
    "🐭": ["mouse"], "🐁": ["mouse2"], "🐀": ["rat"], "🐹": ["hamster"], "🐰": ["rabbit"], "🐇": ["rabbit2"],
    "🐿": ["chipmunk"], "🦫": ["beaver"], "🦔": ["hedgehog"], "🦇": ["bat"], "🐻": ["bear"], "🐨": ["koala"],
    "🐼": ["panda_face"], "🦥": ["sloth"], "🦦": ["otter"], "🦨": ["skunk"], "🦘": ["kangaroo"], "🦡": ["badger"],
    "🐾": ["feet", "paw_prints"], "🦃": ["turkey"], "🐔": ["chicken"], "🐓": ["rooster"], "🐣": ["hatching_chick"],
    "🐤": ["baby_chick"], "🐥": ["hatched_chick"], "🐦": ["bird"], "🐧": ["penguin"], "🕊": ["dove"], "🦅": ["eagle"],
    "🦆": ["duck"], "🦢": ["swan"], "🦉": ["owl"], "🦤": ["dodo"], "🪶": ["feather"], "🦩": ["flamingo"], "🦚": ["peacock"],
    "🦜": ["parrot"], "🐸": ["frog"], "🐊": ["crocodile"], "🐢": ["turtle"], "🦎": ["lizard"], "🐍": ["snake"],
    "🐲": ["dragon_face"], "🐉": ["dragon"], "🦕": ["sauropod"], "🦖": ["t-rex", "trex"], "🐳": ["whale"], "🐋": ["whale2"],
    "🐬": ["dolphin", "flipper"], "🦭": ["seal"], "🐟": ["fish"], "🐠": ["tropical_fish"], "🐡": ["blowfish"],
    "🦈": ["shark"], "🐙": ["octopus"], "🐚": ["shell"], "🐌": ["snail"], "🦋": ["butterfly"], "🐛": ["bug"],
    "🐜": ["ant"], "🐝": ["bee", "honeybee"], "🪲": ["beetle"], "🐞": ["lady_beetle", "ladybug"], "🦗": ["cricket"],
    "🪳": ["cockroach"], "🕷": ["spider"], "🕸": ["spider_web"], "🦂": ["scorpion"], "🦟": ["mosquito"], "🪰": ["fly"],
    "🪱": ["worm"], "🦠": ["microbe"], "💐": ["bouquet"], "🌸": ["cherry_blossom"], "💮": ["white_flower"],
    "🏵": ["rosette"], "🌹": ["rose"], "🥀": ["wilted_flower"], "🌺": ["hibiscus"], "🌻": ["sunflower"], "🌼": ["blossom"],
    "🌷": ["tulip"], "🌱": ["seedling"], "🪴": ["potted_plant"], "🌲": ["evergreen_tree"], "🌳": ["deciduous_tree"],
    "🌴": ["palm_tree"], "🌵": ["cactus"], "🌾": ["ear_of_rice"], "🌿": ["herb"], "☘": ["shamrock"],
    "🍀": ["four_leaf_clover"], "🍁": ["maple_leaf"], "🍂": ["fallen_leaf"], "🍃": ["leaves"],
    "🍇": ["grapes"], "🍈": ["melon"], "🍉": ["watermelon"], "🍊": ["tangerine", "orange", "mandarin"], "🍋": ["lemon"],
    "🍌": ["banana"], "🍍": ["pineapple"], "🥭": ["mango"], "🍎": ["apple"], "🍏": ["green_apple"], "🍐": ["pear"],
    "🍑": ["peach"], "🍒": ["cherries"], "🍓": ["strawberry"], "🫐": ["blueberries"], "🥝": ["kiwi_fruit"],
    "🍅": ["tomato"], "🫒": ["olive"], "🥥": ["coconut"], "🥑": ["avocado"], "🍆": ["eggplant"], "🥔": ["potato"],
    "🥕": ["carrot"], "🌽": ["corn"], "🌶": ["hot_pepper"], "🫑": ["bell_pepper"], "🥒": ["cucumber"],
    "🥬": ["leafy_green"], "🥦": ["broccoli"], "🧄": ["garlic"], "🧅": ["onion"], "🍄": ["mushroom"], "🥜": ["peanuts"],
    "🌰": ["chestnut"], "🍞": ["bread"], "🥐": ["croissant"], "🥖": ["baguette_bread"], "🫓": ["flatbread"],
    "🥨": ["pretzel"], "🥯": ["bagel"], "🥞": ["pancakes"], "🧇": ["waffle"], "🧀": ["cheese"], "🍖": ["meat_on_bone"],
    "🍗": ["poultry_leg"], "🥩": ["cut_of_meat"], "🥓": ["bacon"], "🍔": ["hamburger", "burger"], "🍟": ["fries"],
    "🍕": ["pizza"], "🌭": ["hotdog"], "🥪": ["sandwich"], "🌮": ["taco"], "🌯": ["burrito"], "🫔": ["tamale"],
    "🥙": ["stuffed_flatbread"], "🧆": ["falafel"], "🥚": ["egg"], "🍳": ["fried_egg", "cooking"], "🥘": ["shallow_pan_of_food"],
    "🍲": ["stew"], "🫕": ["fondue"], "🥣": ["bowl_with_spoon"], "🥗": ["green_salad", "salad"], "🍿": ["popcorn"],
    "🧈": ["butter"], "🧂": ["salt"], "🥫": ["canned_food"], "🍱": ["bento"], "🍘": ["rice_cracker"], "🍙": ["rice_ball"],
    "🍚": ["rice"], "🍛": ["curry"], "🍜": ["ramen", "noodles"], "🍝": ["spaghetti"], "🍠": ["sweet_potato"],
    "🍢": ["oden"], "🍣": ["sushi"], "🍤": ["fried_shrimp"], "🍥": ["fish_cake"], "🥮": ["moon_cake"], "🍡": ["dango"],
    "🥟": ["dumpling"], "🥠": ["fortune_cookie"], "🥡": ["takeout_box"], "🦀": ["crab"], "🦞": ["lobster"],
    "🦐": ["shrimp"], "🦑": ["squid"], "🦪": ["oyster"], "🍦": ["icecream"], "🍧": ["shaved_ice"], "🍨": ["ice_cream"],
    "🍩": ["doughnut", "donut"], "🍪": ["cookie"], "🎂": ["birthday"], "🍰": ["cake"], "🧁": ["cupcake"], "🥧": ["pie"],
    "🍫": ["chocolate_bar"], "🍬": ["candy"], "🍭": ["lollipop"], "🍮": ["custard"], "🍯": ["honey_pot"],
    "🍼": ["baby_bottle"], "🥛": ["milk_glass"], "☕": ["coffee"], "🫖": ["teapot"], "🍵": ["tea"], "🍶": ["sake"],
    "🍾": ["champagne"], "🍷": ["wine_glass", "wine"], "🍸": ["cocktail"], "🍹": ["tropical_drink"], "🍺": ["beer"],
    "🍻": ["beers"], "🥂": ["clinking_glasses", "cheers"], "🥃": ["tumbler_glass", "whisky"], "🥤": ["cup_with_straw"],
    "🧋": ["bubble_tea"], "🧃": ["beverage_box"], "🧉": ["mate"], "🧊": ["ice_cube", "ice"], "🥢": ["chopsticks"],
    "🍽": ["plate_with_cutlery"], "🍴": ["fork_and_knife"], "🥄": ["spoon"], "🔪": ["hocho", "knife"], "🏺": ["amphora"],
    "🌍": ["earth_africa"], "🌎": ["earth_americas"], "🌏": ["earth_asia"], "🌐": ["globe_with_meridians"],
    "🗺": ["world_map"], "🗾": ["japan"], "🧭": ["compass"], "🏔": ["mountain_snow"], "⛰": ["mountain"],
    "🌋": ["volcano"], "🗻": ["mount_fuji"], "🏕": ["camping"], "🏖": ["beach_umbrella"], "🏜": ["desert"],
    "🏝": ["desert_island"], "🏞": ["national_park"], "🏟": ["stadium"], "🏛": ["classical_building"],
    "🏗": ["building_construction"], "🧱": ["bricks"], "🪨": ["rock"], "🪵": ["wood"], "🛖": ["hut"], "🏘": ["houses"],
    "🏚": ["derelict_house"], "🏠": ["house"], "🏡": ["house_with_garden"], "🏢": ["office"], "🏣": ["post_office"],
    "🏥": ["hospital"], "🏦": ["bank"], "🏨": ["hotel"], "🏩": ["love_hotel"], "🏪": ["convenience_store"],
    "🏫": ["school"], "🏬": ["department_store"], "🏭": ["factory"], "🏯": ["japanese_castle"],
    "🏰": ["european_castle"], "💒": ["wedding"], "🗼": ["tokyo_tower"], "🗽": ["statue_of_liberty"], "⛪": ["church"],
    "🕌": ["mosque"], "🛕": ["hindu_temple"], "🕍": ["synagogue"], "⛩": ["shinto_shrine"], "🕋": ["kaaba"],
    "⛲": ["fountain"], "⛺": ["tent"], "🌁": ["foggy"], "🌃": ["night_with_stars"], "🏙": ["cityscape"],
    "🌄": ["sunrise_over_mountains"], "🌅": ["sunrise"], "🌆": ["city_sunset"], "🌇": ["city_sunrise"], "🌉": ["bridge_at_night"],
    "♨": ["hotsprings"], "🎠": ["carousel_horse"], "🎡": ["ferris_wheel"], "🎢": ["roller_coaster"], "💈": ["barber"],
    "🎪": ["circus_tent"], "🚂": ["steam_locomotive"], "🚃": ["railway_car"], "🚄": ["bullettrain_side"],
    "🚅": ["bullettrain_front"], "🚆": ["train2"], "🚇": ["metro"], "🚈": ["light_rail"], "🚉": ["station"],
    "🚊": ["tram"], "🚝": ["monorail"], "🚞": ["mountain_railway"], "🚋": ["train"], "🚌": ["bus"],
    "🚍": ["oncoming_bus"], "🚎": ["trolleybus"], "🚐": ["minibus"], "🚑": ["ambulance"], "🚒": ["fire_engine"],
    "🚓": ["police_car"], "🚔": ["oncoming_police_car"], "🚕": ["taxi"], "🚖": ["oncoming_taxi"], "🚗": ["car", "red_car"],
    "🚘": ["oncoming_automobile"], "🚙": ["blue_car"], "🛻": ["pickup_truck"], "🚚": ["truck"],
    "🚛": ["articulated_lorry"], "🚜": ["tractor"], "🏎": ["racing_car"], "🏍": ["motorcycle"], "🛵": ["motor_scooter"],
    "🦽": ["manual_wheelchair"], "🦼": ["motorized_wheelchair"], "🛺": ["auto_rickshaw"], "🚲": ["bike"],
    "🛴": ["kick_scooter"], "🛹": ["skateboard"], "🛼": ["roller_skate"], "🚏": ["busstop"], "🛣": ["motorway"],
    "🛤": ["railway_track"], "🛢": ["oil_drum"], "⛽": ["fuelpump"], "🚨": ["rotating_light"],
    "🚥": ["traffic_light"], "🚦": ["vertical_traffic_light"], "🛑": ["stop_sign"], "🚧": ["construction"],
    "⚓": ["anchor"], "⛵": ["boat", "sailboat"], "🛶": ["canoe"], "🚤": ["speedboat"], "🛳": ["passenger_ship"],
    "⛴": ["ferry"], "🛥": ["motor_boat"], "🚢": ["ship"], "✈": ["airplane"], "🛩": ["small_airplane"],
    "🛫": ["flight_departure"], "🛬": ["flight_arrival"], "🪂": ["parachute"], "💺": ["seat"], "🚁": ["helicopter"],
    "🚟": ["suspension_railway"], "🚠": ["mountain_cableway"], "🚡": ["aerial_tramway"], "🛰": ["artificial_satellite"],
    "🚀": ["rocket"], "🛸": ["flying_saucer"], "🛎": ["bellhop_bell"], "🧳": ["luggage"], "⌛": ["hourglass"],
    "⏳": ["hourglass_flowing_sand"], "⌚": ["watch"], "⏰": ["alarm_clock"], "⏱": ["stopwatch"], "⏲": ["timer_clock"],
    "🕰": ["mantelpiece_clock"], "🌑": ["new_moon"], "🌒": ["waxing_crescent_moon"], "🌓": ["first_quarter_moon"],
    "🌔": ["moon", "waxing_gibbous_moon"], "🌕": ["full_moon"], "🌖": ["waning_gibbous_moon"],
    "🌗": ["last_quarter_moon"], "🌘": ["waning_crescent_moon"], "🌙": ["crescent_moon"], "🌚": ["new_moon_with_face"],
    "🌛": ["first_quarter_moon_with_face"], "🌜": ["last_quarter_moon_with_face"], "🌡": ["thermometer"],
    "☀": ["sunny", "sun"], "🌝": ["full_moon_with_face"], "🌞": ["sun_with_face"], "🪐": ["ringed_planet"],
    "⭐": ["star"], "🌟": ["star2"], "🌠": ["stars"], "🌌": ["milky_way"], "☁": ["cloud"], "⛅": ["partly_sunny"],
    "⛈": ["cloud_with_lightning_and_rain"], "🌤": ["sun_behind_small_cloud"], "🌥": ["sun_behind_large_cloud"],
    "🌦": ["sun_behind_rain_cloud"], "🌧": ["cloud_with_rain", "rain"], "🌨": ["cloud_with_snow"], "🌩": ["cloud_with_lightning"],
    "🌪": ["tornado"], "🌫": ["fog"], "🌬": ["wind_face"], "🌀": ["cyclone"], "🌈": ["rainbow"], "🌂": ["closed_umbrella"],
    "☂": ["open_umbrella"], "☔": ["umbrella"], "⛱": ["parasol_on_ground"], "⚡": ["zap", "lightning"],
    "❄": ["snowflake"], "☃": ["snowman_with_snow"], "⛄": ["snowman"], "☄": ["comet"], "🔥": ["fire", "flame"],
    "💧": ["droplet"], "🌊": ["ocean", "water_wave"],
    "🎃": ["jack_o_lantern", "pumpkin"], "🎄": ["christmas_tree"], "🎆": ["fireworks"], "🎇": ["sparkler"],
    "🧨": ["firecracker"], "✨": ["sparkles"], "🎈": ["balloon"], "🎉": ["tada", "party_popper"], "🎊": ["confetti_ball"],
    "🎋": ["tanabata_tree"], "🎍": ["bamboo"], "🎎": ["dolls"], "🎏": ["flags"], "🎐": ["wind_chime"],
    "🎑": ["rice_scene"], "🧧": ["red_envelope"], "🎀": ["ribbon"], "🎁": ["gift"], "🎗": ["reminder_ribbon"],
    "🎟": ["tickets"], "🎫": ["ticket"], "🎖": ["medal_military"], "🏆": ["trophy"], "🏅": ["medal_sports"],
    "🥇": ["1st_place_medal", "gold"], "🥈": ["2nd_place_medal", "silver"], "🥉": ["3rd_place_medal", "bronze"],
    "⚽": ["soccer", "football"], "⚾": ["baseball"], "🥎": ["softball"], "🏀": ["basketball"], "🏐": ["volleyball"],
    "🏈": ["american_football"], "🏉": ["rugby_football"], "🎾": ["tennis"], "🥏": ["flying_disc"], "🎳": ["bowling"],
    "🏏": ["cricket_game"], "🏑": ["field_hockey"], "🏒": ["ice_hockey", "hockey"], "🥍": ["lacrosse"],
    "🏓": ["ping_pong"], "🏸": ["badminton"], "🥊": ["boxing_glove"], "🥋": ["martial_arts_uniform"], "🥅": ["goal_net"],
    "⛳": ["golf"], "⛸": ["ice_skate"], "🎣": ["fishing_pole_and_fish"], "🤿": ["diving_mask"], "🎽": ["running_shirt_with_sash"],
    "🎿": ["ski"], "🛷": ["sled"], "🥌": ["curling_stone"], "🎯": ["dart", "bullseye"], "🪀": ["yo_yo"], "🪁": ["kite"],
    "🎱": ["8ball"], "🔮": ["crystal_ball"], "🪄": ["magic_wand"], "🧿": ["nazar_amulet"], "🎮": ["video_game"],
    "🕹": ["joystick"], "🎰": ["slot_machine"], "🎲": ["game_die"], "🧩": ["jigsaw"], "🧸": ["teddy_bear"],
    "🪅": ["pinata"], "🪆": ["nesting_dolls"], "♠": ["spades"], "♥": ["hearts"], "♦": ["diamonds"], "♣": ["clubs"],
    "♟": ["chess_pawn"], "🃏": ["black_joker"], "🀄": ["mahjong"], "🎴": ["flower_playing_cards"],
    "🎭": ["performing_arts"], "🖼": ["framed_picture"], "🎨": ["art"], "🧵": ["thread"], "🪡": ["sewing_needle"],
    "🧶": ["yarn"], "🪢": ["knot"], "👓": ["eyeglasses"], "🕶": ["dark_sunglasses"], "🥽": ["goggles"], "🥼": ["lab_coat"],
    "🦺": ["safety_vest"], "👔": ["necktie"], "👕": ["shirt", "tshirt"], "👖": ["jeans"], "🧣": ["scarf"], "🧤": ["gloves"],
    "🧥": ["coat"], "🧦": ["socks"], "👗": ["dress"], "👘": ["kimono"], "🥻": ["sari"], "🩱": ["one_piece_swimsuit"],
    "🩲": ["swim_brief"], "🩳": ["shorts"], "👙": ["bikini"], "👚": ["womans_clothes"], "👛": ["purse"], "👜": ["handbag"],
    "👝": ["pouch"], "🛍": ["shopping"], "🎒": ["school_satchel"], "🩴": ["thong_sandal"], "👞": ["mans_shoe", "shoe"],
    "👟": ["athletic_shoe"], "🥾": ["hiking_boot"], "🥿": ["flat_shoe"], "👠": ["high_heel"], "👡": ["sandal"],
    "🩰": ["ballet_shoes"], "👢": ["boot"], "👑": ["crown"], "👒": ["womans_hat"], "🎩": ["tophat"],
    "🎓": ["mortar_board"], "🧢": ["billed_cap"], "🪖": ["military_helmet"], "⛑": ["rescue_worker_helmet"],
    "📿": ["prayer_beads"], "💄": ["lipstick"], "💍": ["ring"], "💎": ["gem"], "🔇": ["mute"], "🔈": ["speaker"],
    "🔉": ["sound"], "🔊": ["loud_sound"], "📢": ["loudspeaker"], "📣": ["mega"], "📯": ["postal_horn"], "🔔": ["bell"],
    "🔕": ["no_bell"], "🎼": ["musical_score"], "🎵": ["musical_note"], "🎶": ["notes"], "🎙": ["studio_microphone"],
    "🎚": ["level_slider"], "🎛": ["control_knobs"], "🎤": ["microphone"], "🎧": ["headphones"], "📻": ["radio"],
    "🎷": ["saxophone"], "🪗": ["accordion"], "🎸": ["guitar"], "🎹": ["musical_keyboard"], "🎺": ["trumpet"],
    "🎻": ["violin"], "🪕": ["banjo"], "🥁": ["drum"], "🪘": ["long_drum"], "📱": ["iphone", "phone"],
    "📲": ["calling"], "☎": ["telephone"], "📞": ["telephone_receiver"], "📟": ["pager"], "📠": ["fax"],
    "🔋": ["battery"], "🔌": ["electric_plug"], "💻": ["computer", "laptop"], "🖥": ["desktop_computer"], "🖨": ["printer"],
    "⌨": ["keyboard"], "🖱": ["computer_mouse"], "🖲": ["trackball"], "💽": ["minidisc"], "💾": ["floppy_disk"],
    "💿": ["cd"], "📀": ["dvd"], "🧮": ["abacus"], "🎥": ["movie_camera"], "🎞": ["film_strip"], "📽": ["film_projector"],
    "🎬": ["clapper"], "📺": ["tv"], "📷": ["camera"], "📸": ["camera_flash"], "📹": ["video_camera"], "📼": ["vhs"],
    "🔍": ["mag"], "🔎": ["mag_right"], "🕯": ["candle"], "💡": ["bulb", "idea"], "🔦": ["flashlight"],
    "🏮": ["izakaya_lantern", "lantern"], "🪔": ["diya_lamp"], "📔": ["notebook_with_decorative_cover"],
    "📕": ["closed_book"], "📖": ["book", "open_book"], "📗": ["green_book"], "📘": ["blue_book"], "📙": ["orange_book"],
    "📚": ["books"], "📓": ["notebook"], "📒": ["ledger"], "📃": ["page_with_curl"], "📜": ["scroll"],
    "📄": ["page_facing_up"], "📰": ["newspaper"], "🗞": ["newspaper_roll"], "📑": ["bookmark_tabs"],
    "🔖": ["bookmark"], "🏷": ["label"], "💰": ["moneybag"], "🪙": ["coin"], "💴": ["yen"], "💵": ["dollar"],
    "💶": ["euro"], "💷": ["pound"], "💸": ["money_with_wings"], "💳": ["credit_card"], "🧾": ["receipt"],
    "💹": ["chart"], "✉": ["email", "envelope"], "📧": ["e-mail"], "📨": ["incoming_envelope"],
    "📩": ["envelope_with_arrow"], "📤": ["outbox_tray"], "📥": ["inbox_tray"], "📦": ["package"],
    "📫": ["mailbox"], "📪": ["mailbox_closed"], "📬": ["mailbox_with_mail"], "📭": ["mailbox_with_no_mail"],
    "📮": ["postbox"], "🗳": ["ballot_box"], "✏": ["pencil2"], "✒": ["black_nib"], "🖋": ["fountain_pen"],
    "🖊": ["pen"], "🖌": ["paintbrush"], "🖍": ["crayon"], "📝": ["memo", "pencil"], "💼": ["briefcase"],
    "📁": ["file_folder"], "📂": ["open_file_folder"], "🗂": ["card_index_dividers"], "📅": ["date"],
    "📆": ["calendar"], "🗒": ["spiral_notepad"], "🗓": ["spiral_calendar"], "📇": ["card_index"],
    "📈": ["chart_with_upwards_trend"], "📉": ["chart_with_downwards_trend"], "📊": ["bar_chart"],
    "📋": ["clipboard"], "📌": ["pushpin"], "📍": ["round_pushpin"], "📎": ["paperclip"], "🖇": ["paperclips"],
    "📏": ["straight_ruler"], "📐": ["triangular_ruler"], "✂": ["scissors"], "🗃": ["card_file_box"],
    "🗄": ["file_cabinet"], "🗑": ["wastebasket"], "🔒": ["lock"], "🔓": ["unlock"], "🔏": ["lock_with_ink_pen"],
    "🔐": ["closed_lock_with_key"], "🔑": ["key"], "🗝": ["old_key"], "🔨": ["hammer"], "🪓": ["axe"], "⛏": ["pick"],
    "⚒": ["hammer_and_pick"], "🛠": ["hammer_and_wrench", "tools"], "🗡": ["dagger"], "⚔": ["crossed_swords"],
    "🔫": ["gun"], "🪃": ["boomerang"], "🏹": ["bow_and_arrow"], "🛡": ["shield"], "🪚": ["carpentry_saw"],
    "🔧": ["wrench"], "🪛": ["screwdriver"], "🔩": ["nut_and_bolt"], "⚙": ["gear"], "🗜": ["clamp"],
    "⚖": ["balance_scale"], "🦯": ["probing_cane"], "🔗": ["link"], "⛓": ["chains"], "🪝": ["hook"],
    "🧰": ["toolbox"], "🧲": ["magnet"], "🪜": ["ladder"], "⚗": ["alembic"], "🧪": ["test_tube"],
    "🧫": ["petri_dish"], "🧬": ["dna"], "🔬": ["microscope"], "🔭": ["telescope"], "📡": ["satellite"],
    "💉": ["syringe"], "🩸": ["drop_of_blood"], "💊": ["pill"], "🩹": ["adhesive_bandage"], "🩺": ["stethoscope"],
    "🚪": ["door"], "🛗": ["elevator"], "🪞": ["mirror"], "🪟": ["window"], "🛏": ["bed"], "🛋": ["couch_and_lamp"],
    "🪑": ["chair"], "🚽": ["toilet"], "🪠": ["plunger"], "🚿": ["shower"], "🛁": ["bathtub"], "🪤": ["mouse_trap"],
    "🪒": ["razor"], "🧴": ["lotion_bottle"], "🧷": ["safety_pin"], "🧹": ["broom"], "🧺": ["basket"],
    "🧻": ["roll_of_paper"], "🪣": ["bucket"], "🧼": ["soap"], "🪥": ["toothbrush"], "🧽": ["sponge"],
    "🧯": ["fire_extinguisher"], "🛒": ["shopping_cart"], "🚬": ["smoking"], "⚰": ["coffin"], "🪦": ["headstone"],
    "⚱": ["funeral_urn"], "🗿": ["moyai"], "🪧": ["placard"],
    "🏧": ["atm"], "🚮": ["put_litter_in_its_place"], "🚰": ["potable_water"], "♿": ["wheelchair"],
    "🚹": ["mens"], "🚺": ["womens"], "🚻": ["restroom"], "🚼": ["baby_symbol"], "🚾": ["wc"],
    "🛂": ["passport_control"], "🛃": ["customs"], "🛄": ["baggage_claim"], "🛅": ["left_luggage"],
    "⚠": ["warning"], "🚸": ["children_crossing"], "⛔": ["no_entry"], "🚫": ["no_entry_sign"],
    "🚳": ["no_bicycles"], "🚭": ["no_smoking"], "🚯": ["do_not_litter"], "🚱": ["non-potable_water"],
    "🚷": ["no_pedestrians"], "📵": ["no_mobile_phones"], "🔞": ["underage"], "☢": ["radioactive"],
    "☣": ["biohazard"], "⬆": ["arrow_up"], "↗": ["arrow_upper_right"], "➡": ["arrow_right"],
    "↘": ["arrow_lower_right"], "⬇": ["arrow_down"], "↙": ["arrow_lower_left"], "⬅": ["arrow_left"],
    "↖": ["arrow_upper_left"], "↕": ["arrow_up_down"], "↔": ["left_right_arrow"], "↩": ["leftwards_arrow_with_hook"],
    "↪": ["arrow_right_hook"], "⤴": ["arrow_heading_up"], "⤵": ["arrow_heading_down"], "🔃": ["arrows_clockwise"],
    "🔄": ["arrows_counterclockwise"], "🔙": ["back"], "🔚": ["end"], "🔛": ["on"], "🔜": ["soon"], "🔝": ["top"],
    "🛐": ["place_of_worship"], "⚛": ["atom_symbol"], "🕉": ["om"], "✡": ["star_of_david"], "☸": ["wheel_of_dharma"],
    "☯": ["yin_yang"], "✝": ["latin_cross"], "☦": ["orthodox_cross"], "☪": ["star_and_crescent"],
    "☮": ["peace_symbol", "peace"], "🕎": ["menorah"], "🔯": ["six_pointed_star"], "♈": ["aries"], "♉": ["taurus"],
    "♊": ["gemini"], "♋": ["cancer"], "♌": ["leo"], "♍": ["virgo"], "♎": ["libra"], "♏": ["scorpius"],
    "♐": ["sagittarius"], "♑": ["capricorn"], "♒": ["aquarius"], "♓": ["pisces"], "⛎": ["ophiuchus"],
    "🔀": ["twisted_rightwards_arrows", "shuffle"], "🔁": ["repeat"], "🔂": ["repeat_one"], "▶": ["arrow_forward", "play"],
    "⏩": ["fast_forward"], "⏭": ["next_track_button"], "⏯": ["play_or_pause_button"], "◀": ["arrow_backward"],
    "⏪": ["rewind"], "⏮": ["previous_track_button"], "🔼": ["arrow_up_small"], "⏫": ["arrow_double_up"],
    "🔽": ["arrow_down_small"], "⏬": ["arrow_double_down"], "⏸": ["pause_button", "pause"], "⏹": ["stop_button", "stop"],
    "⏺": ["record_button"], "⏏": ["eject_button"], "🎦": ["cinema"], "🔅": ["low_brightness"], "🔆": ["high_brightness"],
    "📶": ["signal_strength"], "📳": ["vibration_mode"], "📴": ["mobile_phone_off"], "♀": ["female_sign"],
    "♂": ["male_sign"], "⚧": ["transgender_symbol"], "✖": ["heavy_multiplication_x"], "➕": ["heavy_plus_sign", "plus"],
    "➖": ["heavy_minus_sign", "minus"], "➗": ["heavy_division_sign"], "♾": ["infinity"], "‼": ["bangbang"],
    "⁉": ["interrobang"], "❓": ["question"], "❔": ["grey_question"], "❕": ["grey_exclamation"], "❗": ["exclamation", "heavy_exclamation_mark"],
    "〰": ["wavy_dash"], "💱": ["currency_exchange"], "💲": ["heavy_dollar_sign"], "⚕": ["medical_symbol"],
    "♻": ["recycle"], "⚜": ["fleur_de_lis"], "🔱": ["trident"], "📛": ["name_badge"], "🔰": ["beginner"],
    "⭕": ["o"], "✅": ["white_check_mark", "check", "done"], "☑": ["ballot_box_with_check"], "✔": ["heavy_check_mark"],
    "❌": ["x", "cross"], "❎": ["negative_squared_cross_mark"], "➰": ["curly_loop"], "➿": ["loop"],
    "〽": ["part_alternation_mark"], "✳": ["eight_spoked_asterisk"], "✴": ["eight_pointed_black_star"],
    "❇": ["sparkle"], "©": ["copyright"], "®": ["registered"], "™": ["tm"], "🔟": ["keycap_ten"],
    "🔠": ["capital_abcd"], "🔡": ["abcd"], "🔢": ["1234"], "🔣": ["symbols"], "🔤": ["abc"], "🅰": ["a"], "🆎": ["ab"],
    "🅱": ["b"], "🆑": ["cl"], "🆒": ["cool_button"], "🆓": ["free"], "ℹ": ["information_source"], "🆔": ["id"],
    "Ⓜ": ["m"], "🆕": ["new"], "🆖": ["ng"], "🅾": ["o2"], "🆗": ["ok"], "🅿": ["parking"], "🆘": ["sos"],
    "🆙": ["up"], "🆚": ["vs"], "🈁": ["koko"], "🈂": ["sa"], "🉐": ["ideograph_advantage"], "🈹": ["congratulations"],
    "🈚": ["secret"], "㊙": ["secret_ideograph"], "㊗": ["congratulations_ideograph"], "🈶": ["u6709"],
    "🔴": ["red_circle"], "🟠": ["orange_circle"], "🟡": ["yellow_circle"], "🟢": ["green_circle"],
    "🔵": ["blue_circle", "large_blue_circle"], "🟣": ["purple_circle"], "🟤": ["brown_circle"], "⚫": ["black_circle"],
    "⚪": ["white_circle"], "🟥": ["red_square"], "🟧": ["orange_square"], "🟨": ["yellow_square"],
    "🟩": ["green_square"], "🟦": ["blue_square"], "🟪": ["purple_square"], "🟫": ["brown_square"],
    "⬛": ["black_large_square"], "⬜": ["white_large_square"], "◼": ["black_medium_square"],
    "◻": ["white_medium_square"], "◾": ["black_medium_small_square"], "◽": ["white_medium_small_square"],
    "▪": ["black_small_square"], "▫": ["white_small_square"], "🔶": ["large_orange_diamond"],
    "🔷": ["large_blue_diamond"], "🔸": ["small_orange_diamond"], "🔹": ["small_blue_diamond"],
    "🔺": ["small_red_triangle"], "🔻": ["small_red_triangle_down"], "💠": ["diamond_shape_with_a_dot_inside"],
    "🔘": ["radio_button"], "🔳": ["white_square_button"], "🔲": ["black_square_button"],
    "🏁": ["checkered_flag"], "🚩": ["triangular_flag_on_post", "red_flag"], "🎌": ["crossed_flags"],
    "🏴": ["black_flag"], "🏳": ["white_flag"],
    "🫠": ["melting_face"], "🫢": ["face_with_open_eyes_and_hand_over_mouth"], "🫣": ["face_with_peeking_eye"],
    "🫡": ["saluting_face"], "🫥": ["dotted_line_face"], "🫤": ["face_with_diagonal_mouth"], "🥹": ["face_holding_back_tears"],
    "🫶": ["heart_hands"], "🫰": ["hand_with_index_finger_and_thumb_crossed"], "🫵": ["index_pointing_at_the_viewer"],
    "🫱": ["rightwards_hand"], "🫲": ["leftwards_hand"], "🫳": ["palm_down_hand"], "🫴": ["palm_up_hand"],
    "🫦": ["biting_lip"], "🪸": ["coral"], "🪷": ["lotus"], "🪹": ["empty_nest"], "🪺": ["nest_with_eggs"],
    "🫘": ["beans"], "🫗": ["pouring_liquid"], "🫙": ["jar"], "🛝": ["playground_slide"], "🛞": ["wheel"],
    "🛟": ["ring_buoy"], "🪩": ["mirror_ball", "disco_ball"], "🪫": ["low_battery"], "🩻": ["x_ray"],
    "🫧": ["bubbles"], "🪬": ["hamsa"], "🩼": ["crutch"], "🩷": ["pink_heart"], "🩵": ["light_blue_heart"],
    "🩶": ["grey_heart"], "🫨": ["shaking_face"], "🫷": ["leftwards_pushing_hand"], "🫸": ["rightwards_pushing_hand"],
    "🫎": ["moose"], "🫏": ["donkey"], "🪽": ["wing"], "🪿": ["goose"], "🪼": ["jellyfish"],
    "🪻": ["hyacinth"], "🫚": ["ginger_root"], "🫛": ["pea_pod"], "🪭": ["folding_hand_fan"], "🪮": ["hair_pick"],
    "🪇": ["maracas"], "🪈": ["flute"], "🪯": ["khanda"], "🛜": ["wireless"],
}


def slug(name: str) -> str:
    s = name.lower()
    s = re.sub(r"[^a-z0-9]+", "_", s).strip("_")
    return s


def main() -> int:
    glyphs: list[tuple[str, str]] = []  # (glyph, unicode slug)
    for lo, hi in RANGES:
        for cp in range(lo, hi + 1):
            if cp in SKIP:
                continue
            try:
                name = unicodedata.name(chr(cp))
            except ValueError:
                continue
            g = chr(cp) + ("️" if cp in TEXT_DEFAULT else "")
            glyphs.append((g, slug(name)))
    for cp, vs in EXTRA:
        try:
            name = unicodedata.name(chr(cp))
        except ValueError:
            continue
        glyphs.append((chr(cp) + ("️" if vs else ""), slug(name)))
    for g, names in SEQUENCES.items():
        glyphs.append((g, names[0]))

    bare = lambda g: g.replace("️", "")
    # A short name belongs to one glyph: an alias wins over another glyph's Unicode name
    # ("cat" is the cat face, as everywhere; the full cat is only "cat2").
    claimed = {a: bare(g) for g, _ in glyphs for a in ALIASES.get(bare(g), []) + SEQUENCES.get(g, [])[1:]}
    seen_alias: set[str] = set()
    out: list[list[str]] = []
    used = set()
    for g, uname in glyphs:
        names: list[str] = []
        for a in ALIASES.get(bare(g), []) + SEQUENCES.get(g, [])[1:]:
            if a not in names:
                names.append(a)
        if uname not in names and claimed.get(uname, bare(g)) == bare(g):
            names.append(uname)
        used.add(bare(g))
        out.append([g, *names])
        seen_alias.update(names)
    missing = [k for k in ALIASES if k not in used]
    if missing:
        print(f"warning: {len(missing)} aliases for glyphs not generated: {' '.join(missing[:20])}", file=sys.stderr)
    OUT.write_text(json.dumps(out, ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8")
    print(f"{len(out)} emoji, {len(seen_alias)} names -> {OUT.relative_to(OUT.parents[4])} (Unicode {unicodedata.unidata_version})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
