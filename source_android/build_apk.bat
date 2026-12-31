@echo off
cd /d "%~dp0"
if exist gradlew.bat (
    call gradlew.bat assembleDebug
) else (
    where gradle >nul 2>&1
    if %errorlevel%==0 (
        gradle assembleDebug
    ) else (
        echo Open this folder in Android Studio to build the APK:
        echo   %cd%
        echo Output will be at: app\build\outputs\apk\debug\app-debug.apk
        pause
    )
)
