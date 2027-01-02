//! Engines of games: they send messages to the methods of a class by their
//! names alone, private ones too, and nothing in the code says so.
use sci_uast::Lang;

/// Unity, to a `MonoBehaviour`, a `ScriptableObject`, a window or a tool of its editor.
const UNITY: &[&str] = &[
    "Awake", "Start", "OnEnable", "OnDisable", "OnDestroy", "Reset", "OnValidate", "Update", "LateUpdate", "FixedUpdate", "OnGUI",
    "OnApplicationFocus", "OnApplicationPause", "OnApplicationQuit", "OnBecameVisible", "OnBecameInvisible", "OnLevelWasLoaded",
    "OnCollisionEnter", "OnCollisionStay", "OnCollisionExit", "OnCollisionEnter2D", "OnCollisionStay2D", "OnCollisionExit2D",
    "OnTriggerEnter", "OnTriggerStay", "OnTriggerExit", "OnTriggerEnter2D", "OnTriggerStay2D", "OnTriggerExit2D",
    "OnControllerColliderHit", "OnJointBreak", "OnJointBreak2D", "OnParticleCollision", "OnParticleSystemStopped", "OnParticleTrigger", "OnParticleUpdateJobScheduled",
    "OnMouseDown", "OnMouseDrag", "OnMouseEnter", "OnMouseExit", "OnMouseOver", "OnMouseUp", "OnMouseUpAsButton",
    "OnPreCull", "OnPreRender", "OnPostRender", "OnRenderImage", "OnRenderObject", "OnWillRenderObject",
    "OnDrawGizmos", "OnDrawGizmosSelected", "OnAnimatorIK", "OnAnimatorMove", "OnAudioFilterRead",
    "OnTransformChildrenChanged", "OnTransformParentChanged", "OnBeforeTransformParentChanged", "OnRectTransformDimensionsChange", "OnCanvasGroupChanged", "OnCanvasHierarchyChanged", "OnDidApplyAnimationProperties",
    "OnConnectedToServer", "OnDisconnectedFromServer", "OnFailedToConnect", "OnNetworkInstantiate", "OnPlayerConnected", "OnPlayerDisconnected", "OnSerializeNetworkView", "OnServerInitialized",
    // Its editor.
    "OnSceneGUI", "OnSceneDrag", "HasFrameBounds", "OnGetFrameBounds", "CreateGUI", "ShowButton", "ModifierKeysChanged", "OnFocus", "OnLostFocus", "OnHierarchyChange", "OnInspectorUpdate", "OnProjectChange", "OnSelectionChange",
    "OnMainWindowMove", "OnTabDetached", "OnAddedAsTab", "OnBeforeRemovedAsTab", "OnDidOpenScene", "OnBackingScaleFactorChanged", "OnWizardCreate", "OnWizardOtherButton", "OnWizardUpdate",
    "OnAssignMaterialModel", "OnGeneratedCSProject", "OnGeneratedSlnSolution", "OnPreGeneratingCSProjectFiles",
    "OnWillCreateAsset", "OnWillDeleteAsset", "OnWillMoveAsset", "OnWillSaveAssets", "OnStatusUpdated", "IsOpenForEdit", "CanOpenForEdit", "FileModeChanged", "MakeEditable",
    // `StateMachineBehaviour`, and the older ones.
    "OnStateEnter", "OnStateUpdate", "OnStateExit", "OnStateMove", "OnStateIK", "OnStateMachineEnter", "OnStateMachineExit",
];

/// Which engine a text of the project tells of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Engines {
    pub unity: bool,
    /// Servers of games that call the hooks of a plugin by reflection.
    pub oxide: bool,
}

impl Engines {
    pub fn add(&mut self, path: &str, source: &str) {
        if path.ends_with(".cs") {
            self.unity |= source.contains("using UnityEngine") || source.contains("using UnityEditor");
            self.oxide |= source.contains("using Oxide.") || source.contains("using Carbon.") || source.contains("namespace Oxide.Plugins");
        }
        self.unity |= path.ends_with("ProjectSettings/ProjectVersion.txt");
    }

    /// Who sends this message to a class whose base is not here.
    pub fn sends(self, lang: Lang, name: &str) -> Option<&'static str> {
        if lang != Lang::CSharp {
            return None;
        }
        let unity = UNITY.contains(&name) || name.starts_with("OnPreprocess") || name.starts_with("OnPostprocess");
        if self.unity && unity {
            return Some("Unity");
        }
        let hook = ["On", "Can"].iter().any(|p| name.strip_prefix(p).is_some_and(|r| r.starts_with(char::is_uppercase))) || matches!(name, "Init" | "Loaded" | "Unload" | "Unloaded" | "LoadDefaultConfig" | "LoadDefaultMessages");
        (self.oxide && hook).then_some("the server of the game")
    }
}

/// Laravel finds an observer and a policy by the name of what happens.
pub fn observes(lang: Lang, class: &str, name: &str) -> bool {
    lang == Lang::Php && (class.ends_with("Observer") && matches!(name, "creating" | "created" | "updating" | "updated" | "saving" | "saved" | "deleting" | "deleted" | "restoring" | "restored" | "forceDeleting" | "forceDeleted" | "retrieved" | "replicating" | "trashed")
        || class.ends_with("Policy") && matches!(name, "before" | "viewAny" | "view" | "create" | "update" | "delete" | "restore" | "forceDelete" | "deleteAny" | "restoreAny" | "forceDeleteAny" | "replicate" | "reorder"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_of_an_engine() {
        let mut engines = Engines::default();
        assert_eq!(engines.sends(Lang::CSharp, "Awake"), None);
        engines.add("Assets/Boot.cs", "using UnityEngine;\n");
        for name in ["Awake", "LateUpdate", "OnTriggerEnter2D", "OnPreprocessTexture", "OnPostprocessAllAssets"] {
            assert_eq!(engines.sends(Lang::CSharp, name), Some("Unity"), "{name}");
        }
        assert_eq!(engines.sends(Lang::CSharp, "OnFire"), None);
        assert_eq!(engines.sends(Lang::Java, "Awake"), None);
        assert!(observes(Lang::Php, "OrderObserver", "created") && !observes(Lang::Php, "Order", "created"));
    }
}
