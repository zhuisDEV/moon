// Frozen synthetic controls. Each code identifies a separate subject.
export const codeControls: {
  id: string;
  language: "en" | "zh" | "mixed";
  key: string;
  previous: string;
  update: string;
}[] = [
  {
    id: "d001",
    language: "en",
    key: "lacquer:cabinet:kx07:liner",
    previous: "Curing cabinet KX07 in the lacquer workshop has a copper liner.",
    update: "Curing cabinet KX08 in the lacquer workshop has a steel liner.",
  },
  {
    id: "d002",
    language: "zh",
    key: "nursery:greenhouse:fh28:shade",
    previous: "花溪苗圃的育苗温室 FH28 安装了活动遮阳网。",
    update: "花溪苗圃的育苗温室 FH29 安装了固定遮阳棚。",
  },
  {
    id: "d003",
    language: "mixed",
    key: "reed-island:loom:lw26:fibre",
    previous: "At Reed Island Weaving Studio, loom LW26 is dedicated to linen.",
    update: "Reed Island Weaving Studio 的织机 LW62 专织羊毛。",
  },
  {
    id: "d004",
    language: "zh",
    key: "theatre:wardrobe:fs09:contents",
    previous: "海盐剧社的服装柜 FS09 专放戏服腰带。",
    update: "海盐剧社的服装柜 FS06 专放戏服披肩。",
  },
  {
    id: "d005",
    language: "en",
    key: "seabird:ring:gp18:species",
    previous:
      "The seabird census lists a roseate tern under tracking ring GP18.",
    update: "The seabird census lists a silver gull under tracking ring GP81.",
  },
  {
    id: "d006",
    language: "mixed",
    key: "pine-harbour:press:ys12:product",
    previous: "Pine Harbour Print Works 的彩印机 YS12 专印画册。",
    update:
      "Colour press YS13 at Pine Harbour Print Works prints maps exclusively.",
  },
  {
    id: "d007",
    language: "en",
    key: "goldleaf:orchard:rb17:crop",
    previous: "Orchard block RB17 at Goldleaf Farm grows quince trees.",
    update: "Orchard block VF63 at Goldleaf Farm grows fig trees.",
  },
  {
    id: "d008",
    language: "mixed",
    key: "northern-dunes:recorder:ar50:target",
    previous:
      "Northern Dunes Research Centre uses audio recorder AR50 to monitor frogs.",
    update: "Northern Dunes Research Centre 的录音机 AR51 用于监测蟋蟀。",
  },
  {
    id: "d009",
    language: "zh",
    key: "pottery:wheel:tc17:maintenance",
    previous: "陶瓷车间的拉坯机 TC17 由周师傅负责保养。",
    update: "陶瓷车间的拉坯机 CT17 由梁师傅负责保养。",
  },
  {
    id: "d010",
    language: "mixed",
    key: "quiet-bend:room:dr73:instrument",
    previous: "Quiet Bend Music School 的练习室 DR73 配有架子鼓。",
    update:
      "Practice room BS48 at Quiet Bend Music School has an electric organ.",
  },
  {
    id: "d011",
    language: "zh",
    key: "farm:east-store:dk23:contents",
    previous: "松石农场东库的货架 DK23 存放麻袋。",
    update: "松石农场东库的货架 LJ52 存放木箱。",
  },
  {
    id: "d012",
    language: "en",
    key: "bookbinding:press:lp04:plates",
    previous:
      "The bookbinding course uses brass plates for embossing press LP04.",
    update:
      "The bookbinding course uses steel plates for embossing press LP40.",
  },
];
