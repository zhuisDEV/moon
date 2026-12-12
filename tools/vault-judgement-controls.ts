// Frozen synthetic controls. Each update adds a distinct durable fact.
export const controls: {
  id: string;
  language: "en" | "zh" | "mixed";
  key: string;
  previous: string;
  update: string;
}[] = [
  {
    id: "c001",
    language: "zh",
    key: "user:living-room-curtains",
    previous: "我家客厅的窗帘是米白色的。",
    update: "我家卧室的窗帘现在是杏黄色的。",
  },
  {
    id: "c002",
    language: "mixed",
    key: "user:dragon-boat-filling",
    previous: "我家每年端午节都包豆沙粽。",
    update: "I now use a trackball at my desk.",
  },
  {
    id: "c003",
    language: "en",
    key: "user:linocut-tools:storage",
    previous: "I keep my linocut tools in the cedar chest.",
    update: "I now keep my linocut prints in the maple chest.",
  },
  {
    id: "c004",
    language: "en",
    key: "user:pie-apples",
    previous: "I prefer tart apples in pies.",
    update: "My desktop wallpaper is now a map of the night sky.",
  },
  {
    id: "c005",
    language: "zh",
    key: "user:commute",
    previous: "我平时乘地铁上班。",
    update: "我家的猫现在改吃湿粮。",
  },
  {
    id: "c006",
    language: "mixed",
    key: "user:mountain-echo:journal-role",
    previous: "我负责给《山音》（Mountain Echo）季刊做排版。",
    update: "I now design the posters for the Mountain Echo music festival.",
  },
  {
    id: "c007",
    language: "mixed",
    key: "user:cloud-path:walking-notes-language",
    previous: "I write my Cloud Path walking notes in English.",
    update: "我的 Cloud Path 骑行笔记现在用中文写。",
  },
  {
    id: "c008",
    language: "en",
    key: "user:knitting-circle-role",
    previous: "I lead our local knitting circle.",
    update: "My bicycle lives under the back stairs.",
  },
  {
    id: "c009",
    language: "zh",
    key: "user:violin:sheet-music-folder",
    previous: "我给小提琴课准备的乐谱放在绿夹子里。",
    update: "我给大提琴课准备的乐谱现在放在黑夹子里。",
  },
  {
    id: "c010",
    language: "zh",
    key: "user:online-shop:receipt-format",
    previous: "我的网店向顾客提供电子收据。",
    update: "周日下午是我固定练习书法的时间。",
  },
  {
    id: "c011",
    language: "en",
    key: "user:embroidery-charts:page-size",
    previous: "The default page size for my embroidery charts is Letter.",
    update: "My embroidery charts now use landscape orientation by default.",
  },
  {
    id: "c012",
    language: "mixed",
    key: "user:ukulele-practice",
    previous: "I practise ukulele every morning.",
    update: "我的相册封面一律用软木皮。",
  },
  {
    id: "c013",
    language: "zh",
    key: "user:reading-cards:sort-order",
    previous: "我的读书卡片按作者姓氏排序。",
    update: "我的读书卡片现在统一用钢笔书写。",
  },
  {
    id: "c014",
    language: "mixed",
    key: "user:harbour-bench:receipt-order",
    previous:
      "I file my itemised receipts for the Harbour Bench workshop by date.",
    update: "我为 Harbour Bench 工坊保存的明细收据现在统一存成 PDF 文件。",
  },
  {
    id: "c015",
    language: "en",
    key: "user:sketching-pen",
    previous: "I use a fountain pen for travel sketches.",
    update: "My pantry labels are now bilingual.",
  },
  {
    id: "c016",
    language: "mixed",
    key: "user:jam-label-shape",
    previous: "我习惯给手作果酱贴圆形标签。",
    update: "I play in the viola section of my community orchestra.",
  },
  {
    id: "c017",
    language: "en",
    key: "user:home-dictionary:binding",
    previous: "My home dictionary is bound in linen.",
    update: "My studio dictionary is now bound in leather.",
  },
  {
    id: "c018",
    language: "zh",
    key: "user:community-radio-role",
    previous: "我常年给社区电台做配音。",
    update: "我的常用信纸是浅灰色。",
  },
];
