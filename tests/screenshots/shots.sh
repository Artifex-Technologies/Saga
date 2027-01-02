# shellcheck shell=bash disable=SC2034,SC2154 # read by Yggdrasil's scripts/screenshots.sh, never run by itself
# Saga's pictures in docs/screenshots, made again from an Yggdrasil checkout, on its headless compositor in a sandbox:
#
#   scripts/screenshots.sh --from ../Saga
#
# The notes are made up (tests/screenshots/home).
# The README's pictures (docs/pictures) are the window cut out of these: 1340x860 from 290,100.
shots() {
    local notes=/home/example/Documents/Notes
    shot notes                          desktop app saga "$notes/Travel/Coast in May.md"
    shot notes-light                    desktop app saga "$notes/Travel/Coast in May.md"
    shot notes-draw                     desktop app saga "$notes/Garden/Spring planting.md"
    # these two are in Yggdrasil's docs/APPS.md as well
    shot notes-markdown                 desktop app saga "$notes/Travel/Coast in May.md"
    shot notes-markdown-source          desktop app saga "$notes/Travel/Coast in May.md"
    shot notes-both                     desktop app saga "$notes/Travel/Coast in May.md"
    shot notes-find                     desktop app saga "$notes/Reading list.md"
    shot notes-undo                     desktop app saga "$notes/Reading list.md"
}

# the vegetable bed, drawn on its note: a highlighted date, the bed, its rows, and a label with an arrow for each
BED="window 320 130 1280 800; key ctrl+shift+d; wait 2; press Highlighter; press Color: Yellow; draw 666 328 704 328 718 328 731 328 744 328 758 328 771 328 785 328 798 328; press Rectangle; press Color: Ink; draw 560 480 615 522 670 565 725 608 780 650 835 692 890 735 945 778 1000 820; press Pen; press Color: Green; draw 590 520 596 527 602 529 608 526 614 519 620 513 626 511 632 516 638 523 644 528 650 528 656 523 662 516 668 511 674 512 680 518 687 525 693 529 699 527 705 520 711 514 717 511 723 514 729 521 735 527 741 529 747 525 753 518 759 512 765 511 771 516 777 524 783 528 789 528 795 522 801 515 807 511 813 513 819 519 825 526 831 529 837 526 843 520 849 513 855 511 861 515 867 522 873 528 880 529 886 524 892 517 898 512 904 512 910 517 916 524 922 529 928 528 934 521 940 514 946 511 952 513 958 520 964 527 970 529; draw 590 545 596 552 602 554 608 551 614 544 620 538 626 536 632 541 638 548 644 553 650 553 656 548 662 541 668 536 674 537 680 543 687 550 693 554 699 552 705 545 711 539 717 536 723 539 729 546 735 552 741 554 747 550 753 543 759 537 765 536 771 541 777 549 783 553 789 553 795 547 801 540 807 536 813 538 819 544 825 551 831 554 837 551 843 545 849 538 855 536 861 540 867 547 873 553 880 554 886 549 892 542 898 537 904 537 910 542 916 549 922 554 928 553 934 546 940 539 946 536 952 538 958 545 964 552 970 554; press Ellipse; press Color: Red; draw 607 597 610 600 614 604 617 607 620 610 623 613 626 616 630 620 633 623; draw 687 597 690 600 694 604 697 607 700 610 703 613 706 616 710 620 713 623; draw 767 597 770 600 774 604 777 607 780 610 783 613 786 616 790 620 793 623; draw 847 597 850 600 854 604 857 607 860 610 863 613 866 616 870 620 873 623; draw 927 597 930 600 934 604 937 607 940 610 943 613 946 616 950 620 953 623; draw 607 652 610 655 614 658 617 662 620 665 623 668 626 672 630 675 633 678; draw 687 652 690 655 694 658 697 662 700 665 703 668 706 672 710 675 713 678; draw 767 652 770 655 774 658 777 662 780 665 783 668 786 672 790 675 793 678; draw 847 652 850 655 854 658 857 662 860 665 863 668 866 672 870 675 873 678; draw 927 652 930 655 934 658 937 662 940 665 943 668 946 672 950 675 953 678; press Pen; press Color: Orange; draw 590 740 596 745 602 750 608 753 614 754 620 753 626 750 632 745 638 739 644 734 650 730 656 727 662 726 668 728 674 731 680 736 687 741 693 747 699 751 705 753 711 754 717 752 723 748 729 743 735 738 741 733 747 729 753 726 759 726 765 728 771 732 777 737 783 743 789 748 795 752 801 754 807 754 813 751 819 747 825 742 831 737 837 732 843 728 849 726 855 727 861 729 867 733 873 739 880 744 886 749 892 752 898 754 904 753 910 750 916 746 922 741 928 735 934 730 940 727 946 726 952 727 958 730 964 735 970 740; draw 590 780 596 785 602 790 608 793 614 794 620 793 626 790 632 785 638 779 644 774 650 770 656 767 662 766 668 768 674 771 680 776 687 781 693 787 699 791 705 793 711 794 717 792 723 788 729 783 735 778 741 773 747 769 753 766 759 766 765 768 771 772 777 777 783 783 789 788 795 792 801 794 807 794 813 791 819 787 825 782 831 777 837 772 843 768 849 766 855 767 861 769 867 773 873 779 880 784 886 789 892 792 898 794 904 793 910 790 916 786 922 781 928 775 934 770 940 767 946 766 952 767 958 770 964 775 970 780; press Medium; press Arrow; press Color: Blue; draw 1090 533 1080 533 1070 533 1061 533 1051 533 1041 533 1032 533 1022 533 1012 533; draw 1090 638 1080 638 1070 638 1061 638 1051 638 1041 638 1032 638 1022 638 1012 638; draw 1090 760 1080 760 1070 760 1061 760 1051 760 1041 760 1032 760 1022 760 1012 760; press Text; press Color: Ink; tap 1106 519; wait 1; type Peas, by the fence; key Return; wait 1; tap 1106 624; wait 1; type Radishes; key Return; wait 1; tap 1106 746; wait 1; type Beans, after the frost; key Return; wait 1; press Pen; pointer 1500 860; wait 1"
TABS="key ctrl+t; type Call the garage about the brakes; key Return; type Thursday or Friday morning; key ctrl+t; type Shopping; key Return; type milk, flour, lemons; key Return; type olive oil, oat milk"
ACTIONS=(
    [notes]="window 320 130 1280 800; key ctrl+shift+l; wait 2"
    [notes-light]="window 320 130 1280 800; key ctrl+shift+l; wait 2"
    [notes-draw]="$BED"
    [notes-markdown]="window 500 196 920 640; wait 1"
    [notes-markdown-source]="window 500 196 920 640; key ctrl+e; wait 1"
    [notes-both]="window 320 130 1280 800; key ctrl+shift+e; wait 2"
    [notes-find]="window 500 196 920 640; $TABS; key ctrl+h; type milk; wait 1"
    [notes-undo]="window 500 196 920 640; $TABS; key ctrl+w"
)

# Each picture starts without the tabs of the one before; the sidebar has a pinned note, recent ones and two coloured tags.
before_app() {
    local state=$HOME/.local/state/yggdrasil/notes notes=$HOME/Documents/Notes now
    rm -rf "${state:?}"
    mkdir -p "$state"
    chmod 0700 "$state"
    printf -v now '%(%s)T' -1
    cat > "$state/library.json" <<EOF
{"version": 1, "recent": [
  {"path": "$notes/Travel/Coast in May.md", "opened": $((now - 600))},
  {"path": "$notes/Garden/Spring planting.md", "opened": $((now - 7200))},
  {"path": "$notes/Home/Paint colours.md", "opened": $((now - 90000))},
  {"path": "$notes/Home/Bike service.md", "opened": $((now - 180000))}],
 "pins": ["$notes/Travel/Packing list.md"]}
EOF
    setfattr -n user.xdg.tags -v Blue "$notes/Travel/Coast in May.md" "$notes/Travel/Packing list.md"
    setfattr -n user.xdg.tags -v Green "$notes/Garden/Spring planting.md" "$notes/Garden/Compost.md"
}
