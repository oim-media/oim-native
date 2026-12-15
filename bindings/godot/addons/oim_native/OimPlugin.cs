// Copyright (c) 2026 Xue Studios LLC
// SPDX-License-Identifier: Apache-2.0

#if TOOLS
using Godot;

namespace Oim.Godot;

[Tool]
public partial class OimPlugin : EditorPlugin
{
    public override void _EnterTree()
    {
        var script = GD.Load<Script>("res://addons/oim_native/OimTextureRect.cs");
        AddCustomType("OimTextureRect", "TextureRect", script, null);
    }

    public override void _ExitTree()
    {
        RemoveCustomType("OimTextureRect");
    }
}
#endif
