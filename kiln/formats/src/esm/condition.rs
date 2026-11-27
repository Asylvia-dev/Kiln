//! Skyrim CTDA and its immediately following CIS1/CIS2 fields. Function names,
//! parameter signatures and type overrides follow xEdit's wbCTDAFunctions and
//! wbCTDAParam{1,2}Decider in wbDefinitionsTES5.pas.
//! https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.x/Core/wbDefinitionsTES5.pas
use super::{quest::ReaderError, MergedIndex, MergedRecord};
use crate::bin::latin1;

/// Low five bits of CTDA Type. The upper three encode the comparison operator.
pub mod flags {
    pub const OR: u8 = 1;
    pub const USE_ALIASES: u8 = 1 << 1;
    pub const USE_GLOBAL: u8 = 1 << 2;
    pub const USE_PACKAGE_DATA: u8 = 1 << 3;
    pub const SWAP_SUBJECT_AND_TARGET: u8 = 1 << 4;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Actor,
    ActorBase,
    ActorValue,
    AdvanceAction,
    Alias,
    Alignment,
    AssociationType,
    Axis,
    CastingSource,
    Cell,
    Class,
    CrimeType,
    CriticalStage,
    EncounterZone,
    EquipType,
    Event,
    EventData,
    Faction,
    Float,
    FormList,
    FormType,
    Furniture,
    FurnitureAnim,
    FurnitureEntry,
    Global,
    IdleForm,
    Integer,
    InventoryObject,
    Keyword,
    Knowable,
    Location,
    MagicEffect,
    MagicItem,
    MiscStat,
    None,
    ObjectReference,
    Owner,
    Package,
    Packdata,
    Perk,
    Quest,
    QuestStage,
    Race,
    RefType,
    ReferencableObject,
    Region,
    Scene,
    Sex,
    Shout,
    VATSValueFunction,
    VATSValueParam,
    VariableName,
    VoiceType,
    WardState,
    Weather,
    WorldSpace,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Equal,
    NotEqual,
    Greater,
    GreaterEqual,
    Less,
    LessEqual,
}
impl Operator {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Equal => "==",
            Self::NotEqual => "!=",
            Self::Greater => ">",
            Self::GreaterEqual => ">=",
            Self::Less => "<",
            Self::LessEqual => "<=",
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Comparison {
    Value(f32),
    Global(Option<u32>),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Argument {
    Unused,
    Form(Option<u32>),
    Alias(i32),
    PackageData(u32),
    Integer(i32),
    Float(f32),
    Variable,
    Code(u32),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    pub kind: Kind,
    pub value: Argument,
    pub raw: u32,
    pub string: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum RunOn {
    Subject,
    Target,
    Reference(Option<u32>),
    CombatTarget,
    LinkedReference,
    QuestAlias(i32),
    PackageData(i32),
    EventData(i32),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Condition {
    Known(DecodedCondition),
    Unknown {
        bytes: Vec<u8>,
        strings: Vec<([u8; 4], Vec<u8>)>,
        issues: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct DecodedCondition {
    pub flags: u8,
    pub operator: Operator,
    pub comparison: Comparison,
    pub raw_comparison: u32,
    pub function: u16,
    pub name: &'static str,
    pub parameters: [Parameter; 2],
    pub run_on: RunOn,
    pub run_on_code: u32,
    pub raw_reference: u32,
    pub argument3: i32,
}

#[rustfmt::skip]
pub fn signature(index: u16) -> Option<(&'static str, Kind, Kind)> {
    use Kind::*;
    Some(match index {
        0 => ("GetWantBlocking", None, None),
        1 => ("GetDistance", ObjectReference, None),
        5 => ("GetLocked", None, None),
        6 => ("GetPos", Axis, None),
        8 => ("GetAngle", Axis, None),
        10 => ("GetStartingPos", Axis, None),
        11 => ("GetStartingAngle", Axis, None),
        12 => ("GetSecondsPassed", None, None),
        14 => ("GetActorValue", ActorValue, None),
        18 => ("GetCurrentTime", None, None),
        24 => ("GetScale", None, None),
        25 => ("IsMoving", None, None),
        26 => ("IsTurning", None, None),
        27 => ("GetLineOfSight", ObjectReference, None),
        32 => ("GetInSameCell", ObjectReference, None),
        35 => ("GetDisabled", None, None),
        36 => ("MenuMode", Integer, None),
        39 => ("GetDisease", None, None),
        41 => ("GetClothingValue", None, None),
        42 => ("SameFaction", Actor, None),
        43 => ("SameRace", Actor, None),
        44 => ("SameSex", Actor, None),
        45 => ("GetDetected", Actor, None),
        46 => ("GetDead", None, None),
        47 => ("GetItemCount", InventoryObject, None),
        48 => ("GetGold", None, None),
        49 => ("GetSleeping", None, None),
        50 => ("GetTalkedToPC", None, None),
        53 => ("GetScriptVariable", ObjectReference, VariableName),
        56 => ("GetQuestRunning", Quest, None),
        58 => ("GetStage", Quest, None),
        59 => ("GetStageDone", Quest, QuestStage),
        60 => ("GetFactionRankDifference", Faction, Actor),
        61 => ("GetAlarmed", None, None),
        62 => ("IsRaining", None, None),
        63 => ("GetAttacked", None, None),
        64 => ("GetIsCreature", None, None),
        65 => ("GetLockLevel", None, None),
        66 => ("GetShouldAttack", Actor, None),
        67 => ("GetInCell", Cell, None),
        68 => ("GetIsClass", Class, None),
        69 => ("GetIsRace", Race, None),
        70 => ("GetIsSex", Sex, None),
        71 => ("GetInFaction", Faction, None),
        72 => ("GetIsID", ReferencableObject, None),
        73 => ("GetFactionRank", Faction, None),
        74 => ("GetGlobalValue", Global, None),
        75 => ("IsSnowing", None, None),
        77 => ("GetRandomPercent", None, None),
        79 => ("GetQuestVariable", Quest, VariableName),
        80 => ("GetLevel", None, None),
        81 => ("IsRotating", None, None),
        84 => ("GetDeadCount", ActorBase, None),
        91 => ("GetIsAlerted", None, None),
        98 => ("GetPlayerControlsDisabled", Integer, Integer),
        99 => ("GetHeadingAngle", ObjectReference, None),
        101 => ("IsWeaponMagicOut", None, None),
        102 => ("IsTorchOut", None, None),
        103 => ("IsShieldOut", None, None),
        106 => ("IsFacingUp", None, None),
        107 => ("GetKnockedState", None, None),
        108 => ("GetWeaponAnimType", None, None),
        109 => ("IsWeaponSkillType", ActorValue, None),
        110 => ("GetCurrentAIPackage", None, None),
        111 => ("IsWaiting", None, None),
        112 => ("IsIdlePlaying", None, None),
        116 => ("IsIntimidatedbyPlayer", None, None),
        117 => ("IsPlayerInRegion", Region, None),
        118 => ("GetActorAggroRadiusViolated", None, None),
        122 => ("GetCrime", Actor, CrimeType),
        123 => ("IsGreetingPlayer", None, None),
        125 => ("IsGuard", None, None),
        127 => ("HasBeenEaten", None, None),
        128 => ("GetStaminaPercentage", None, None),
        129 => ("GetPCIsClass", Class, None),
        130 => ("GetPCIsRace", Race, None),
        131 => ("GetPCIsSex", Sex, None),
        132 => ("GetPCInFaction", Faction, None),
        133 => ("SameFactionAsPC", None, None),
        134 => ("SameRaceAsPC", None, None),
        135 => ("SameSexAsPC", None, None),
        136 => ("GetIsReference", ObjectReference, None),
        141 => ("IsTalking", None, None),
        142 => ("GetWalkSpeed", None, None),
        143 => ("GetCurrentAIProcedure", None, None),
        144 => ("GetTrespassWarningLevel", None, None),
        145 => ("IsTrespassing", None, None),
        146 => ("IsInMyOwnedCell", None, None),
        147 => ("GetWindSpeed", None, None),
        148 => ("GetCurrentWeatherPercent", None, None),
        149 => ("GetIsCurrentWeather", Weather, None),
        150 => ("IsContinuingPackagePCNear", None, None),
        152 => ("GetIsCrimeFaction", Faction, None),
        153 => ("CanHaveFlames", None, None),
        154 => ("HasFlames", None, None),
        157 => ("GetOpenState", None, None),
        159 => ("GetSitting", None, None),
        161 => ("GetIsCurrentPackage", Package, None),
        162 => ("IsCurrentFurnitureRef", ObjectReference, None),
        163 => ("IsCurrentFurnitureObj", Furniture, None),
        170 => ("GetDayOfWeek", None, None),
        172 => ("GetTalkedToPCParam", Actor, None),
        175 => ("IsPCSleeping", None, None),
        176 => ("IsPCAMurderer", None, None),
        180 => ("HasSameEditorLocAsRef", ObjectReference, Keyword),
        181 => ("HasSameEditorLocAsRefAlias", Alias, Keyword),
        182 => ("GetEquipped", InventoryObject, None),
        185 => ("IsSwimming", None, None),
        190 => ("GetAmountSoldStolen", None, None),
        192 => ("GetIgnoreCrime", None, None),
        193 => ("GetPCExpelled", Faction, None),
        195 => ("GetPCFactionMurder", Faction, None),
        197 => ("GetPCEnemyofFaction", Faction, None),
        199 => ("GetPCFactionAttack", Faction, None),
        203 => ("GetDestroyed", None, None),
        214 => ("HasMagicEffect", MagicEffect, None),
        215 => ("GetDefaultOpen", None, None),
        219 => ("GetAnimAction", None, None),
        223 => ("IsSpellTarget", MagicItem, None),
        224 => ("GetVATSMode", None, None),
        225 => ("GetPersuasionNumber", None, None),
        226 => ("GetVampireFeed", None, None),
        227 => ("GetCannibal", None, None),
        228 => ("GetIsClassDefault", Class, None),
        229 => ("GetClassDefaultMatch", None, None),
        230 => ("GetInCellParam", Cell, ObjectReference),
        235 => ("GetVatsTargetHeight", None, None),
        237 => ("GetIsGhost", None, None),
        242 => ("GetUnconscious", None, None),
        244 => ("GetRestrained", None, None),
        246 => ("GetIsUsedItem", ReferencableObject, None),
        247 => ("GetIsUsedItemType", FormType, None),
        248 => ("IsScenePlaying", Scene, None),
        249 => ("IsInDialogueWithPlayer", None, None),
        250 => ("GetLocationCleared", Location, None),
        254 => ("GetIsPlayableRace", None, None),
        255 => ("GetOffersServicesNow", None, None),
        258 => ("HasAssociationType", Actor, AssociationType),
        259 => ("HasFamilyRelationship", Actor, None),
        261 => ("HasParentRelationship", Actor, None),
        262 => ("IsWarningAbout", FormList, None),
        263 => ("IsWeaponOut", None, None),
        264 => ("HasSpell", MagicItem, None),
        265 => ("IsTimePassing", None, None),
        266 => ("IsPleasant", None, None),
        267 => ("IsCloudy", None, None),
        274 => ("IsSmallBump", None, None),
        277 => ("GetBaseActorValue", ActorValue, None),
        278 => ("IsOwner", Owner, None),
        280 => ("IsCellOwner", Cell, Owner),
        282 => ("IsHorseStolen", None, None),
        285 => ("IsLeftUp", None, None),
        286 => ("IsSneaking", None, None),
        287 => ("IsRunning", None, None),
        288 => ("GetFriendHit", None, None),
        289 => ("IsInCombat", Integer, None),
        300 => ("IsInInterior", None, None),
        304 => ("IsWaterObject", None, None),
        305 => ("GetPlayerAction", None, None),
        306 => ("IsActorUsingATorch", None, None),
        309 => ("IsXBox", None, None),
        310 => ("GetInWorldspace", WorldSpace, None),
        312 => ("GetPCMiscStat", MiscStat, None),
        313 => ("GetPairedAnimation", None, None),
        314 => ("IsActorAVictim", None, None),
        315 => ("GetTotalPersuasionNumber", None, None),
        318 => ("GetIdleDoneOnce", None, None),
        320 => ("GetNoRumors", None, None),
        323 => ("GetCombatState", None, None),
        325 => ("GetWithinPackageLocation", Packdata, None),
        327 => ("IsRidingMount", None, None),
        329 => ("IsFleeing", None, None),
        332 => ("IsInDangerousWater", None, None),
        338 => ("GetIgnoreFriendlyHits", None, None),
        339 => ("IsPlayersLastRiddenMount", None, None),
        353 => ("IsActor", None, None),
        354 => ("IsEssential", None, None),
        358 => ("IsPlayerMovingIntoNewSpace", None, None),
        359 => ("GetInCurrentLoc", Location, None),
        360 => ("GetInCurrentLocAlias", Alias, None),
        361 => ("GetTimeDead", None, None),
        362 => ("HasLinkedRef", Keyword, None),
        365 => ("IsChild", None, None),
        366 => ("GetStolenItemValueNoCrime", Faction, None),
        367 => ("GetLastPlayerAction", None, None),
        368 => ("IsPlayerActionActive", Integer, None),
        370 => ("IsTalkingActivatorActor", Actor, None),
        372 => ("IsInList", FormList, None),
        373 => ("GetStolenItemValue", Faction, None),
        375 => ("GetCrimeGoldViolent", Faction, None),
        376 => ("GetCrimeGoldNonviolent", Faction, None),
        378 => ("HasShout", Shout, None),
        381 => ("GetHasNote", Integer, None),
        390 => ("GetHitLocation", None, None),
        391 => ("IsPC1stPerson", None, None),
        396 => ("GetCauseofDeath", None, None),
        397 => ("IsLimbGone", Integer, None),
        398 => ("IsWeaponInList", FormList, None),
        402 => ("IsBribedbyPlayer", None, None),
        403 => ("GetRelationshipRank", ObjectReference, None),
        407 => ("GetVATSValue", VATSValueFunction, VATSValueParam),
        408 => ("IsKiller", Actor, None),
        409 => ("IsKillerObject", FormList, None),
        410 => ("GetFactionCombatReaction", Faction, Faction),
        414 => ("Exists", ObjectReference, None),
        415 => ("GetGroupMemberCount", None, None),
        416 => ("GetGroupTargetCount", None, None),
        426 => ("GetIsVoiceType", VoiceType, None),
        427 => ("GetPlantedExplosive", None, None),
        429 => ("IsScenePackageRunning", None, None),
        430 => ("GetHealthPercentage", None, None),
        432 => ("GetIsObjectType", FormType, None),
        434 => ("GetDialogueEmotion", None, None),
        435 => ("GetDialogueEmotionValue", None, None),
        437 => ("GetIsCreatureType", Integer, None),
        444 => ("GetInCurrentLocFormList", FormList, None),
        445 => ("GetInZone", EncounterZone, None),
        446 => ("GetVelocity", Axis, None),
        447 => ("GetGraphVariableFloat", VariableName, None),
        448 => ("HasPerk", Perk, Integer),
        449 => ("GetFactionRelation", Actor, None),
        450 => ("IsLastIdlePlayed", IdleForm, None),
        453 => ("GetPlayerTeammate", None, None),
        454 => ("GetPlayerTeammateCount", None, None),
        458 => ("GetActorCrimePlayerEnemy", None, None),
        459 => ("GetCrimeGold", Faction, None),
        463 => ("IsPlayerGrabbedRef", ObjectReference, None),
        465 => ("GetKeywordItemCount", Keyword, None),
        470 => ("GetDestructionStage", None, None),
        473 => ("GetIsAlignment", Alignment, None),
        476 => ("IsProtected", None, None),
        477 => ("GetThreatRatio", Actor, None),
        479 => ("GetIsUsedItemEquipType", EquipType, None),
        487 => ("IsCarryable", None, None),
        488 => ("GetConcussed", None, None),
        491 => ("GetMapMarkerVisible", None, None),
        493 => ("PlayerKnows", Knowable, None),
        494 => ("GetPermanentActorValue", ActorValue, None),
        495 => ("GetKillingBlowLimb", None, None),
        497 => ("CanPayCrimeGold", None, None),
        499 => ("GetDaysInJail", None, None),
        500 => ("EPAlchemyGetMakingPoison", None, None),
        501 => ("EPAlchemyEffectHasKeyword", Keyword, None),
        503 => ("GetAllowWorldInteractions", None, None),
        508 => ("GetLastHitCritical", None, None),
        513 => ("IsCombatTarget", Actor, None),
        515 => ("GetVATSRightAreaFree", ObjectReference, None),
        516 => ("GetVATSLeftAreaFree", ObjectReference, None),
        517 => ("GetVATSBackAreaFree", ObjectReference, None),
        518 => ("GetVATSFrontAreaFree", ObjectReference, None),
        519 => ("GetLockIsBroken", None, None),
        520 => ("IsPS3", None, None),
        521 => ("IsWin32", None, None),
        522 => ("GetVATSRightTargetVisible", ObjectReference, None),
        523 => ("GetVATSLeftTargetVisible", ObjectReference, None),
        524 => ("GetVATSBackTargetVisible", ObjectReference, None),
        525 => ("GetVATSFrontTargetVisible", ObjectReference, None),
        528 => ("IsInCriticalStage", CriticalStage, None),
        530 => ("GetXPForNextLevel", None, None),
        533 => ("GetInfamy", Faction, None),
        534 => ("GetInfamyViolent", Faction, None),
        535 => ("GetInfamyNonViolent", Faction, None),
        543 => ("GetQuestCompleted", Quest, None),
        547 => ("IsGoreDisabled", None, None),
        550 => ("IsSceneActionComplete", Scene, Integer),
        552 => ("GetSpellUsageNum", MagicItem, None),
        554 => ("GetActorsInHigh", None, None),
        555 => ("HasLoaded3D", None, None),
        560 => ("HasKeyword", Keyword, None),
        561 => ("HasRefType", RefType, None),
        562 => ("LocationHasKeyword", Keyword, None),
        563 => ("LocationHasRefType", RefType, None),
        565 => ("GetIsEditorLocation", Location, None),
        566 => ("GetIsAliasRef", Alias, None),
        567 => ("GetIsEditorLocAlias", Alias, None),
        568 => ("IsSprinting", None, None),
        569 => ("IsBlocking", None, None),
        570 => ("HasEquippedSpell", CastingSource, None),
        571 => ("GetCurrentCastingType", CastingSource, None),
        572 => ("GetCurrentDeliveryType", CastingSource, None),
        574 => ("GetAttackState", None, None),
        576 => ("GetEventData", Event, EventData),
        577 => ("IsCloserToAThanB", ObjectReference, ObjectReference),
        579 => ("GetEquippedShout", Shout, None),
        580 => ("IsBleedingOut", None, None),
        584 => ("GetRelativeAngle", ObjectReference, Axis),
        589 => ("GetMovementDirection", None, None),
        590 => ("IsInScene", None, None),
        591 => ("GetRefTypeDeadCount", Location, RefType),
        592 => ("GetRefTypeAliveCount", Location, RefType),
        594 => ("GetIsFlying", None, None),
        595 => ("IsCurrentSpell", MagicItem, CastingSource),
        596 => ("SpellHasKeyword", CastingSource, Keyword),
        597 => ("GetEquippedItemType", CastingSource, None),
        598 => ("GetLocationAliasCleared", Alias, None),
        600 => ("GetLocAliasRefTypeDeadCount", Alias, RefType),
        601 => ("GetLocAliasRefTypeAliveCount", Alias, RefType),
        602 => ("IsWardState", WardState, None),
        603 => ("IsInSameCurrentLocAsRef", ObjectReference, Keyword),
        604 => ("IsInSameCurrentLocAsRefAlias", Alias, Keyword),
        605 => ("LocAliasIsLocation", Alias, Location),
        606 => ("GetKeywordDataForLocation", Location, Keyword),
        608 => ("GetKeywordDataForAlias", Alias, Keyword),
        610 => ("LocAliasHasKeyword", Alias, Keyword),
        611 => ("IsNullPackageData", Packdata, None),
        612 => ("GetNumericPackageData", Integer, None),
        613 => ("IsFurnitureAnimType", FurnitureAnim, None),
        614 => ("IsFurnitureEntryType", FurnitureEntry, None),
        615 => ("GetHighestRelationshipRank", None, None),
        616 => ("GetLowestRelationshipRank", None, None),
        617 => ("HasAssociationTypeAny", AssociationType, None),
        618 => ("HasFamilyRelationshipAny", None, None),
        619 => ("GetPathingTargetOffset", Axis, None),
        620 => ("GetPathingTargetAngleOffset", Axis, None),
        621 => ("GetPathingTargetSpeed", None, None),
        622 => ("GetPathingTargetSpeedAngle", Axis, None),
        623 => ("GetMovementSpeed", None, None),
        624 => ("GetInContainer", ObjectReference, None),
        625 => ("IsLocationLoaded", Location, None),
        626 => ("IsLocAliasLoaded", Alias, None),
        627 => ("IsDualCasting", None, None),
        629 => ("GetVMQuestVariable", Quest, VariableName),
        630 => ("GetVMScriptVariable", ObjectReference, VariableName),
        631 => ("IsEnteringInteractionQuick", None, None),
        632 => ("IsCasting", None, None),
        633 => ("GetFlyingState", None, None),
        635 => ("IsInFavorState", None, None),
        636 => ("HasTwoHandedWeaponEquipped", None, None),
        637 => ("IsExitingInstant", None, None),
        638 => ("IsInFriendStateWithPlayer", None, None),
        639 => ("GetWithinDistance", ObjectReference, Float),
        640 => ("GetActorValuePercent", ActorValue, None),
        641 => ("IsUnique", None, None),
        642 => ("GetLastBumpDirection", None, None),
        644 => ("IsInFurnitureState", FurnitureAnim, None),
        645 => ("GetIsInjured", None, None),
        646 => ("GetIsCrashLandRequest", None, None),
        647 => ("GetIsHastyLandRequest", None, None),
        650 => ("IsLinkedTo", ObjectReference, Keyword),
        651 => ("GetKeywordDataForCurrentLocation", Keyword, None),
        652 => ("GetInSharedCrimeFaction", ObjectReference, None),
        654 => ("GetBribeSuccess", None, None),
        655 => ("GetIntimidateSuccess", None, None),
        656 => ("GetArrestedState", None, None),
        657 => ("GetArrestingActor", None, None),
        659 => ("EPTemperingItemIsEnchanted", None, None),
        660 => ("EPTemperingItemHasKeyword", Keyword, None),
        664 => ("GetReplacedItemType", CastingSource, None),
        672 => ("IsAttacking", None, None),
        673 => ("IsPowerAttacking", None, None),
        674 => ("IsLastHostileActor", None, None),
        675 => ("GetGraphVariableInt", VariableName, None),
        676 => ("GetCurrentShoutVariation", None, None),
        678 => ("ShouldAttackKill", Actor, None),
        680 => ("GetActivatorHeight", None, None),
        681 => ("EPMagic_IsAdvanceSkill", ActorValue, None),
        682 => ("WornHasKeyword", Keyword, None),
        683 => ("GetPathingCurrentSpeed", None, None),
        684 => ("GetPathingCurrentSpeedAngle", Axis, None),
        691 => ("EPModSkillUsage_AdvanceObjectHasKeyword", Keyword, None),
        692 => ("EPModSkillUsage_IsAdvanceAction", AdvanceAction, None),
        693 => ("EPMagic_SpellHasKeyword", Keyword, None),
        694 => ("GetNoBleedoutRecovery", None, None),
        696 => ("EPMagic_SpellHasSkill", ActorValue, None),
        697 => ("IsAttackType", Keyword, None),
        698 => ("IsAllowedToFly", None, None),
        699 => ("HasMagicEffectKeyword", Keyword, None),
        700 => ("IsCommandedActor", None, None),
        701 => ("IsStaggered", None, None),
        702 => ("IsRecoiling", None, None),
        703 => ("IsExitingInteractionQuick", None, None),
        704 => ("IsPathing", None, None),
        705 => ("GetShouldHelp", Actor, None),
        706 => ("HasBoundWeaponEquipped", CastingSource, None),
        707 => ("GetCombatTargetHasKeyword", Keyword, None),
        709 => ("GetCombatGroupMemberCount", None, None),
        710 => ("IsIgnoringCombat", None, None),
        711 => ("GetLightLevel", None, None),
        713 => ("SpellHasCastingPerk", Perk, None),
        714 => ("IsBeingRidden", None, None),
        715 => ("IsUndead", None, None),
        716 => ("GetRealHoursPassed", None, None),
        718 => ("IsUnlockedDoor", None, None),
        719 => ("IsHostileToActor", Actor, None),
        720 => ("GetTargetHeight", ObjectReference, None),
        721 => ("IsPoison", None, None),
        722 => ("WornApparelHasKeywordCount", Keyword, None),
        723 => ("GetItemHealthPercent", None, None),
        724 => ("EffectWasDualCast", None, None),
        725 => ("GetKnockedStateEnum", None, None),
        726 => ("DoesNotExist", None, None),
        730 => ("IsOnFlyingMount", None, None),
        731 => ("CanFlyHere", None, None),
        732 => ("IsFlyingMountPatrolQueud", None, None),
        733 => ("IsFlyingMountFastTravelling", None, None),
        734 => ("IsOverEncumbered", None, None),
        735 => ("GetActorWarmth", None, None),
        1024 => ("GetSKSEVersion", None, None),
        1025 => ("GetSKSEVersionMinor", None, None),
        1026 => ("GetSKSEVersionBeta", None, None),
        1027 => ("GetSKSERelease", None, None),
        1028 => ("ClearInvalidRegistrations", None, None),
        _ => return Option::None,
    })
}

impl MergedIndex {
    /// Read one CTDA with its string parameters. The count includes each consumed CIS field.
    pub fn condition(
        &self,
        rec: &MergedRecord,
        fields: &[([u8; 4], &[u8])],
    ) -> Result<(Condition, usize), ReaderError> {
        let Some((tag, bytes)) = fields.first() else {
            return Err(ReaderError("missing CTDA".into()));
        };
        if tag != b"CTDA" {
            return Err(ReaderError("expected CTDA".into()));
        }
        let consumed = 1 + fields[1..]
            .iter()
            .take_while(|(t, _)| matches!(t, b"CIS1" | b"CIS2"))
            .count();
        let word = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        let mut issues = Vec::new();
        if bytes.len() != 32 {
            issues.push(format!("CTDA size {} (expected 32)", bytes.len()));
        } else {
            let op = bytes[0] >> 5;
            let function = u16::from_le_bytes([bytes[8], bytes[9]]);
            let run_on = word(20);
            if op > 5 {
                issues.push(format!("unknown CTDA operator {op}"));
            }
            if signature(function).is_none() {
                issues.push(format!("unknown CTDA function {function}"));
            }
            if run_on > 7 {
                issues.push(format!("unknown CTDA run-on {run_on}"));
            }
        }
        let mut strings = [None; 2];
        for (tag, text) in &fields[1..consumed] {
            let slot = usize::from(tag == b"CIS2");
            if strings[slot].replace(*text).is_some() {
                issues.push(format!("repeated CIS{} in CTDA", slot + 1));
            }
        }
        if !issues.is_empty() {
            return Ok((
                Condition::Unknown {
                    bytes: bytes.to_vec(),
                    strings: fields[1..consumed].iter().map(|(tag, b)| (*tag, b.to_vec())).collect(),
                    issues,
                },
                consumed,
            ));
        }
        let flags = bytes[0];
        let operator = match flags >> 5 {
            0 => Operator::Equal,
            1 => Operator::NotEqual,
            2 => Operator::Greater,
            3 => Operator::GreaterEqual,
            4 => Operator::Less,
            5 => Operator::LessEqual,
            n => return Err(ReaderError(format!("unknown CTDA operator {n}"))),
        };
        let link = |raw| self.resolve(rec, raw).map(|f| f.map(|f| f.global));
        let raw_comparison = word(4);
        let comparison = if flags & flags::USE_GLOBAL != 0 {
            Comparison::Global(link(raw_comparison)?)
        } else {
            Comparison::Value(f32::from_bits(raw_comparison))
        };
        let function = u16::from_le_bytes([bytes[8], bytes[9]]);
        let (name, a, b) =
            signature(function).ok_or_else(|| ReaderError(format!("unknown CTDA function {function}")))?;
        let parameter = |mut kind, raw| -> Result<Parameter, ReaderError> {
            if matches!(kind, Kind::ObjectReference | Kind::Actor | Kind::Package) {
                // TES5 uses the ordinary alias override even for GetIsCurrentPackage.
                // The [INFO:00020D3C] exception is in the FO4 definitions. In Skyrim.esm
                // 00020D3C is a RoadChunkS04 REFR and contains no CTDA.
                // https://github.com/TES5Edit/TES5Edit/blob/5d23c1ace5de760080c281e0fbc900a7c170452a/Core/wbDefinitionsTES5.pas#L701-L722
                // https://github.com/TES5Edit/TES5Edit/blob/5d23c1ace5de760080c281e0fbc900a7c170452a/Core/wbDefinitionsFO4.pas#L833-L845
                if flags & flags::USE_ALIASES != 0 {
                    kind = Kind::Alias;
                } else if flags & flags::USE_PACKAGE_DATA != 0 {
                    kind = Kind::Packdata;
                }
            }
            let value = match kind {
                Kind::Actor
                | Kind::ActorBase
                | Kind::AssociationType
                | Kind::Cell
                | Kind::Class
                | Kind::EncounterZone
                | Kind::EquipType
                | Kind::EventData
                | Kind::Faction
                | Kind::FormList
                | Kind::Furniture
                | Kind::Global
                | Kind::IdleForm
                | Kind::InventoryObject
                | Kind::Keyword
                | Kind::Knowable
                | Kind::Location
                | Kind::MagicEffect
                | Kind::MagicItem
                | Kind::ObjectReference
                | Kind::Owner
                | Kind::Package
                | Kind::Quest
                | Kind::Perk
                | Kind::Race
                | Kind::ReferencableObject
                | Kind::RefType
                | Kind::Region
                | Kind::Scene
                | Kind::Shout
                | Kind::VoiceType
                | Kind::Weather
                | Kind::WorldSpace => Argument::Form(link(raw)?),
                Kind::VATSValueParam if matches!(word(12), 0..=3 | 9 | 10) => Argument::Form(link(raw)?),
                Kind::Alias => Argument::Alias(raw as i32),
                Kind::Packdata => Argument::PackageData(raw),
                Kind::Integer | Kind::QuestStage => Argument::Integer(raw as i32),
                Kind::Float => Argument::Float(f32::from_bits(raw)),
                Kind::None => Argument::Unused,
                Kind::VariableName => Argument::Variable,
                _ => Argument::Code(raw),
            };
            Ok(Parameter {
                kind,
                value,
                raw,
                string: None,
            })
        };
        let mut parameters = [parameter(a, word(12))?, parameter(b, word(16))?];
        for (param, value) in parameters.iter_mut().zip(strings) {
            param.string = value.map(latin1);
        }
        let run_on_code = word(20);
        let raw_reference = word(24);
        let argument3 = word(28) as i32;
        // The reference union is a FormID only for run-on 2. Run-ons 5..7
        // select their index or event member with the following word. E.g.,
        // Skyrim.esm MQ203 uses arg3 0x34 (Esbern); PACK 00108E85 uses input
        // 0x11 (Player); INFO 000358AE uses event member 0x3152 (Actor 1).
        // https://github.com/TES5Edit/TES5Edit/blob/5d23c1ace5de760080c281e0fbc900a7c170452a/Core/wbDefinitionsCommon.pas#L6083-L6100
        // https://github.com/TES5Edit/TES5Edit/blob/5d23c1ace5de760080c281e0fbc900a7c170452a/Core/wbDefinitionsTES5.pas#L3997-L4023
        let run_on = match run_on_code {
            0 => RunOn::Subject,
            1 => RunOn::Target,
            2 => RunOn::Reference(link(raw_reference)?),
            3 => RunOn::CombatTarget,
            4 => RunOn::LinkedReference,
            5 => RunOn::QuestAlias(argument3),
            6 => RunOn::PackageData(argument3),
            7 => RunOn::EventData(argument3),
            n => return Err(ReaderError(format!("unknown CTDA run-on {n}"))),
        };
        Ok((
            Condition::Known(DecodedCondition {
                flags,
                operator,
                comparison,
                raw_comparison,
                function,
                name,
                parameters,
                run_on,
                run_on_code,
                raw_reference,
                argument3,
            }),
            consumed,
        ))
    }
}
