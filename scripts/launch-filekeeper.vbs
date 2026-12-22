Option Explicit

Dim shell, fso, folder, exe, extra, i
Set shell = CreateObject("WScript.Shell")
Set fso = CreateObject("Scripting.FileSystemObject")

folder = fso.GetParentFolderName(WScript.ScriptFullName)
exe = fso.BuildPath(folder, "filekeeper.exe")
extra = ""
For i = 0 To WScript.Arguments.Count - 1
    extra = extra & " " & Chr(34) & WScript.Arguments(i) & Chr(34)
Next

shell.Run Chr(34) & exe & Chr(34) & " start --tray" & extra, 0, False
