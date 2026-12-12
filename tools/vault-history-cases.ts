// Frozen synthetic histories. Each string is a separate human utterance.
// Keep the query and expected values out of the worker's model prompts.
export const stories: {
  id: string;
  language: "en" | "zh" | "mixed";
  first: string;
  second: string;
  update: string;
  decoy: string;
  query: string;
  obsolete: string;
  current: string;
}[] = [
  {
    id: "h001",
    language: "en",
    first:
      "Our Paper Kestrel book club PK6831 meets on the first Tuesday of each month.",
    second:
      "The Paper Kestrel book club rotates the choice of novel among its members.",
    update:
      "The Paper Kestrel book club PK6831 now meets on the second Saturday of each month.",
    decoy:
      "The Paper Kite book club PK6381 meets every fortnight at the town hall.",
    query: "PK6831",
    obsolete: "first Tuesday",
    current: "second Saturday",
  },
  {
    id: "h002",
    language: "zh",
    first: "花溪果园的冷藏库 HC4927 由东门收货。",
    second: "花溪果园的冷藏库只收装在周转箱里的水果。",
    update: "花溪果园冷藏库 HC4927 的固定收货入口已改为北门。",
    decoy: "花涧果园冷藏库 HC4921 的收货入口在河堤旁。",
    query: "HC4927",
    obsolete: "东门",
    current: "北门",
  },
  {
    id: "h003",
    language: "mixed",
    first:
      "The Linen Comet podcast LC3582 releases each episode in FLAC format.",
    second: "Linen Comet 播客每集都附有逐字稿。",
    update: "Linen Comet 播客 LC3582 的每集音频现统一以 MP3 格式发布。",
    decoy: "Linen Coast 播客 LC3592 的音频以 AAC 格式发布。",
    query: "LC3582",
    obsolete: "FLAC",
    current: "MP3",
  },
  {
    id: "h004",
    language: "zh",
    first: "青瓦剧团 QW6752 的常设排练场是石榴厅。",
    second: "青瓦剧团每次排练都先做半小时形体训练。",
    update: "青瓦剧团 QW6752 已将常设排练场迁至海棠厅。",
    decoy: "青石剧团 QW6572 常年在文化馆的顶层排练。",
    query: "QW6752",
    obsolete: "石榴厅",
    current: "海棠厅",
  },
  {
    id: "h005",
    language: "mixed",
    first: "我们给 Amber Finch 相机项目 AF9274 定的默认曝光时间是 15 秒。",
    second:
      "The Amber Finch camera project stores each frame with a weather log.",
    update:
      "The Amber Finch camera project AF9274 now uses a default exposure of 40 seconds.",
    decoy:
      "The Amber Flash camera project AF9247 uses a fixed aperture for every exposure.",
    query: "AF9274",
    obsolete: "15 秒",
    current: "40 seconds",
  },
  {
    id: "h006",
    language: "en",
    first: "The Mallow Ridge pottery range MR8146 has a satin white glaze.",
    second:
      "Every piece in the Mallow Ridge pottery range bears a stamped fern.",
    update:
      "We now finish the Mallow Ridge pottery range MR8146 in a glossy jade glaze.",
    decoy: "The Mallow River pottery range MR8148 has a speckled glaze.",
    query: "MR8146",
    obsolete: "satin white",
    current: "glossy jade",
  },
  {
    id: "h007",
    language: "mixed",
    first:
      "For the Copper Sprout seed library CS2658, the borrowing limit is six packets per person.",
    second: "Copper Sprout 种子图书馆按播种季节给种子分类。",
    update: "Copper Sprout 种子图书馆 CS2658 现在每人最多可借九包种子。",
    decoy: "Copper Spring 种子图书馆 CS2685 规定每家每年只能借一次种子。",
    query: "CS2658",
    obsolete: "six packets",
    current: "九包",
  },
  {
    id: "h008",
    language: "en",
    first: "I keep the Tideglass survey kit TG4719 in the upstairs cupboard.",
    second: "The Tideglass survey kit includes a folding ruler and a compass.",
    update:
      "The permanent storage spot for the Tideglass survey kit TG4719 is now the cellar locker.",
    decoy: "I keep the Tidegrass survey kit TG4179 in the shed by the pump.",
    query: "TG4719",
    obsolete: "upstairs cupboard",
    current: "cellar locker",
  },
  {
    id: "h009",
    language: "zh",
    first: "南栀周刊 NZ5329 的固定截稿时间是每周三中午。",
    second: "南栀周刊的每篇插图稿都要附上作者简介。",
    update: "南栀周刊 NZ5329 现在统一在每周四傍晚截稿。",
    decoy: "南枝周刊 NZ5326 每逢双周的周五截稿。",
    query: "NZ5329",
    obsolete: "每周三中午",
    current: "每周四傍晚",
  },
  {
    id: "h010",
    language: "en",
    first: "The Fogbell ferry service FB2843 departs from Willow Pier.",
    second: "The Fogbell ferry service carries bicycles at no extra charge.",
    update:
      "Juniper Wharf is now the regular departure point for the Fogbell ferry service FB2843.",
    decoy:
      "The Fogbank ferry service FB2845 departs from the old quarry landing.",
    query: "FB2843",
    obsolete: "Willow Pier",
    current: "Juniper Wharf",
  },
  {
    id: "h011",
    language: "mixed",
    first: "Velvet Acorn 插画档案 VA4192 按画家姓氏排列。",
    second: "The Velvet Acorn illustration archive holds only hand-drawn work.",
    update:
      "The Velvet Acorn illustration archive VA4192 is now sorted by publication year.",
    decoy:
      "The Velvet Arch illustration archive VA4197 is sorted by publisher.",
    query: "VA4192",
    obsolete: "画家姓氏",
    current: "publication year",
  },
  {
    id: "h012",
    language: "zh",
    first: "松灯民宿 SD8536 的标准退房时间是上午十点。",
    second: "松灯民宿的每间客房都有独立阳台。",
    update: "松灯民宿 SD8536 已将标准退房时间延至中午十二点。",
    decoy: "松亭民宿 SD8563 的住客需要在上午九点前退房。",
    query: "SD8536",
    obsolete: "上午十点",
    current: "中午十二点",
  },
  {
    id: "h013",
    language: "zh",
    first: "白鹭车间 BL7428 把成品装进牛皮纸袋。",
    second: "白鹭车间的每件成品都有独立的批次标签。",
    update: "白鹭车间 BL7428 的成品包装现已统一改用棉布袋。",
    decoy: "白鸥车间 BL7438 的成品包装是可回收纸盒。",
    query: "BL7428",
    obsolete: "牛皮纸袋",
    current: "棉布袋",
  },
  {
    id: "h014",
    language: "en",
    first: "The Pebble Torch zine PT6938 normally uses portrait orientation.",
    second: "The Pebble Torch zine uses a two-column layout for interviews.",
    update:
      "We've switched the Pebble Torch zine PT6938 to landscape orientation as its default.",
    decoy: "The Pebble Track zine PT6983 uses square pages for every issue.",
    query: "PT6938",
    obsolete: "portrait",
    current: "landscape",
  },
  {
    id: "h015",
    language: "mixed",
    first: "The Maple Lantern string quartet ML8317 tunes to 440 Hz.",
    second: "Maple Lantern 弦乐四重奏的演出曲目全部由成员编曲。",
    update: "Maple Lantern 弦乐四重奏 ML8317 现已改用 442 赫兹作为标准音高。",
    decoy: "Maple Landing 弦乐四重奏 ML8371 演奏时采用巴洛克音高。",
    query: "ML8317",
    obsolete: "440 Hz",
    current: "442 赫兹",
  },
  {
    id: "h016",
    language: "en",
    first: "The Birch Echo map app BE5726 caches downloaded tiles for 14 days.",
    second: "The Birch Echo map app lets walkers annotate trails offline.",
    update:
      "The cache lifetime for downloaded tiles in the Birch Echo map app BE5726 is now 28 days.",
    decoy: "The Birch Edge map app BE5276 deletes cached tiles after a week.",
    query: "BE5726",
    obsolete: "14 days",
    current: "28 days",
  },
  {
    id: "h017",
    language: "zh",
    first: "蓝帆游泳班 LF3815 每期固定上八节课。",
    second: "蓝帆游泳班要求学员自备泳镜。",
    update: "蓝帆游泳班 LF3815 现已调整为每期十二节课。",
    decoy: "蓝湾游泳班 LF3851 每期安排两次水下摄影课。",
    query: "LF3815",
    obsolete: "八节课",
    current: "十二节课",
  },
  {
    id: "h018",
    language: "mixed",
    first: "Silver Thimble 拼布小组 ST6249 的入门套装配的是竹制绣绷。",
    second:
      "The Silver Thimble quilting group teaches beginners to piece fabric by hand.",
    update:
      "The Silver Thimble quilting group ST6249 now supplies a steel hoop in its starter kit.",
    decoy:
      "The Silver Thread quilting group ST6294 supplies a hoop made of beechwood.",
    query: "ST6249",
    obsolete: "竹制绣绷",
    current: "steel hoop",
  },
  {
    id: "h019",
    language: "mixed",
    first:
      "We pack the Clover Basin tableware line CB7193 in crates of sixteen bowls.",
    second: "Clover Basin 餐具系列的每箱碗都要单独称重。",
    update: "Clover Basin 餐具系列 CB7193 的装箱规格已改为每箱二十只碗。",
    decoy: "Clover Bay 餐具系列 CB7139 的碗按每箱十只装运。",
    query: "CB7193",
    obsolete: "sixteen bowls",
    current: "二十只碗",
  },
  {
    id: "h020",
    language: "zh",
    first: "竹影茶室 ZY2674 的招牌冷泡茶以龙井为茶底。",
    second: "竹影茶室的招牌冷泡茶不加糖。",
    update: "竹影茶室 ZY2674 现在用白牡丹做招牌冷泡茶的茶底。",
    decoy: "竹语茶室 ZY2647 用茉莉花茶做冷泡茶的茶底。",
    query: "ZY2674",
    obsolete: "龙井",
    current: "白牡丹",
  },
  {
    id: "h021",
    language: "en",
    first:
      "The Fernwick chess ladder FW9352 uses a ten-minute clock per player.",
    second: "The Fernwick chess ladder breaks ties by head-to-head results.",
    update:
      "Players in the Fernwick chess ladder FW9352 now get fifteen minutes each on the clock.",
    decoy: "The Fenwick chess ladder FW9325 allows an hour per player.",
    query: "FW9352",
    obsolete: "ten-minute",
    current: "fifteen minutes",
  },
  {
    id: "h022",
    language: "zh",
    first: "星桥木偶展 XQ5184 的常设讲解语言是普通话。",
    second: "星桥木偶展的展品全都由旧戏班捐赠。",
    update: "星桥木偶展 XQ5184 的常设讲解语言现已改为粤语。",
    decoy: "星河木偶展 XQ5148 的常设讲解语言是法语。",
    query: "XQ5184",
    obsolete: "普通话",
    current: "粤语",
  },
  {
    id: "h023",
    language: "mixed",
    first: "River Opal 自行车队 RO8425 的固定集合地点是钟楼广场。",
    second: "The River Opal cycling team rides a coastal loop every Sunday.",
    update:
      "The River Opal cycling team RO8425 now meets at the lighthouse gates for every ride.",
    decoy:
      "The River Oak cycling team RO8452 meets at a disused railway platform.",
    query: "RO8425",
    obsolete: "钟楼广场",
    current: "lighthouse gates",
  },
  {
    id: "h024",
    language: "en",
    first: "The Dusk Petal mural DP3961 has a cobalt blue background.",
    second: "The Dusk Petal mural features silhouettes of local birds.",
    update:
      "The background of the Dusk Petal mural DP3961 has been repainted burnt orange.",
    decoy: "The Dust Petal mural DP3916 has a pale grey background.",
    query: "DP3961",
    obsolete: "cobalt blue",
    current: "burnt orange",
  },
];
