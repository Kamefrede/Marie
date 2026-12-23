# Literata, cut for the story text

Literata 3.103 from Google Fonts, SIL Open Font License 1.1 ([Literata-OFL.txt](Literata-OFL.txt)). The two files are static instances
at weight 400 and the optical size 24 px has on the Vita's 220 pixels per inch, 24 x 72 / 220 = 7.8545 points:

    fonttools varLib.instancer Literata.ttf opsz=7.8545 wght=400 --static -o Literata-24.ttf
    fonttools varLib.instancer Literata-Italic.ttf opsz=7.8545 wght=400 --static -o Literata-Italic-24.ttf
