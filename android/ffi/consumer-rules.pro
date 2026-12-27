# JNA's archive brings no rules of its own. These are from its FAQ:
# https://github.com/java-native-access/jna/blob/master/www/FrequentlyAskedQuestions.md
-dontwarn java.awt.*
-keep class com.sun.jna.* { *; }
-keep class * extends com.sun.jna.* { *; }
-keepclassmembers class * extends com.sun.jna.* { public *; }
